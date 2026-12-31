//! Game save backup. Where each game keeps its saves comes from the Ludusavi manifest (data from PCGamingWiki). Versions are
//! plain folders in the Electron edition's format, stored by template so they also restore on another user or PC.
use crate::discover::{self, Found};
use crate::fsx::{self, Fail, Res, fail};
use crate::library::{self, Game};
use dh_core::{proc, settings, web};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

const MANIFEST: &str = "https://raw.githubusercontent.com/mtkennerly/ludusavi-manifest/master/data/manifest.yaml";
const WEEK: i64 = 7 * 86_400_000;
const SAFETY: &str = "before-restore";
static BUSY: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub backup_root: String,
    pub keep: usize,
    pub auto_on_exit: bool,
    pub custom: Vec<Custom>,
    pub imported: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Custom {
    pub name: String,
    pub paths: Vec<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self { backup_root: known_folder(Known::Documents).join("DarkHub Saves").display().to_string(), keep: 10, auto_on_exit: false, custom: vec![], imported: false }
    }
}
pub fn load() -> Settings {
    let mut s: Settings = settings::load("saves");
    if !s.imported {
        // read once; the Electron edition's file is never written
        if let Some(e) = std::fs::read(settings::electron_dir().join(r"saves\settings.json")).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok()) {
            s = e;
        }
        s.imported = true;
    }
    s.keep = s.keep.clamp(1, 100);
    if !Path::new(&s.backup_root).is_absolute() {
        s.backup_root = Settings::default().backup_root;
    }
    s
}

enum Known {
    Documents,
    LocalLow,
}
fn known_folder(k: Known) -> PathBuf {
    use windows::Win32::UI::Shell::*;
    let (id, usual) = match k {
        Known::Documents => (FOLDERID_Documents, "Documents"),
        Known::LocalLow => (FOLDERID_LocalAppDataLow, r"AppData\LocalLow"),
    };
    let s = unsafe {
        SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            s
        })
    };
    s.map_or_else(|| PathBuf::from(var("USERPROFILE")).join(usual), PathBuf::from)
}
fn var(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

// ------------------------------------------------------------------ manifest
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    pub steam: Option<u64>,
    pub dirs: Vec<String>,
    pub files: Vec<String>,
    pub registry: Vec<String>,
}
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Index {
    etag: Option<String>,
    checked: i64,
    games: Vec<Entry>,
}

mod yaml {
    use serde::{Deserialize, de::IgnoredAny};
    use std::collections::BTreeMap;
    #[derive(Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    pub struct Game {
        pub files: Option<BTreeMap<String, Option<Rule>>>,
        pub registry: Option<BTreeMap<String, Option<Rule>>>,
        pub install_dir: Option<BTreeMap<String, IgnoredAny>>,
        pub steam: Option<Steam>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Steam {
        pub id: Option<u64>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Rule {
        pub when: Option<Vec<When>>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct When {
        pub os: Option<String>,
    }
    impl Rule {
        pub fn windows(&self) -> bool {
            self.when.as_ref().is_none_or(|w| w.is_empty() || w.iter().any(|x| x.os.as_deref().is_none_or(|o| o == "windows")))
        }
    }
}

/// Windows save locations of every game in the manifest.
pub fn index(text: &str) -> Res<Vec<Entry>> {
    let m: std::collections::BTreeMap<String, Option<yaml::Game>> = serde_yaml_ng::from_str(text).map_err(|e| fail("A lista de jogos veio em um formato inesperado:", "The game list came in an unexpected format:").with(e))?;
    let ok = |r: &Option<yaml::Rule>| r.as_ref().is_none_or(yaml::Rule::windows);
    Ok(m.into_iter().filter_map(|(name, g)| {
        let g = g?;
        let e = Entry {
            name,
            steam: g.steam.and_then(|s| s.id),
            dirs: g.install_dir.unwrap_or_default().into_keys().collect(),
            files: g.files.unwrap_or_default().into_iter().filter(|(p, r)| ok(r) && !p.contains("<xdg") && !p.contains("<home>/.") && !p.starts_with('~')).map(|x| x.0).collect(),
            // only this user's registry: putting back machine-wide keys is out of scope
            registry: g.registry.unwrap_or_default().into_iter().filter(|(k, r)| ok(r) && hkcu(k)).map(|x| x.0).collect(),
        };
        (!e.files.is_empty() || !e.registry.is_empty()).then_some(e)
    }).collect())
}
fn hkcu(k: &str) -> bool {
    let k = k.replace('/', "\\").to_uppercase();
    k.strip_prefix("HKEY_CURRENT_USER\\").is_some_and(|r| r.trim_matches('\\').contains('\\')) // never a whole top key such as Software
}

/// The list, downloaded when missing, asked for, or older than a week. Offline, the old one keeps working.
fn list(force: bool, stage: &dyn Fn(bool)) -> Res<Vec<Entry>> {
    let old: Index = settings::load("saves-index");
    let has = !old.games.is_empty();
    if has && !force && fsx::now_ms() - old.checked < WEEK {
        return Ok(old.games);
    }
    stage(false);
    let mut q = web::agent(Duration::from_secs(300)).get(MANIFEST);
    if let (true, Some(e)) = (has, &old.etag) {
        q = q.header("If-None-Match", e);
    }
    let mut new = match q.call() {
        Ok(mut r) if r.status() == 200 => {
            let etag = r.headers().get("etag").and_then(|h| h.to_str().ok()).map(String::from);
            r.body_mut().with_config().limit(64 << 20).read_to_string().map(|b| Some((etag, b)))
        }
        Ok(_) => Ok(None),
        Err(e) => Err(e),
    };
    let next = match new.as_mut() {
        Ok(Some((etag, body))) => {
            stage(true);
            match index(body) {
                Ok(games) => Index { etag: etag.take(), checked: fsx::now_ms(), games },
                Err(_) if has => return Ok(old.games), // the one from before still works
                Err(e) => return Err(e),
            }
        }
        Ok(None) if has => Index { checked: fsx::now_ms(), ..old },
        Err(_) if has => return Ok(old.games),
        Ok(None) => return Err(fail("A lista de jogos não respondeu como esperado.", "The game list did not answer as expected.")),
        Err(e) => return Err(fail("Não foi possível baixar a lista de jogos:", "Could not download the game list:").with(e)),
    };
    let _ = settings::save("saves-index", &next); // without it, the list is only asked for again
    Ok(next.games)
}

// ------------------------------------------------------------------- matching
/// Same key for the same game across stores: letters and digits only, accents dropped.
pub fn name_key(s: &str) -> String {
    // taken apart they would be the letters TM and SM
    let s = s.replace(['™', '℠'], "").to_lowercase();
    let s = if s.is_ascii() { s } else {
        use windows::Win32::Globalization::{NormalizationKD, NormalizeString};
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut out = vec![0u16; w.len() * 6 + 16];
        let n = unsafe { NormalizeString(NormalizationKD, &w, Some(&mut out)) };
        if n > 0 { String::from_utf16_lossy(&out[..n as usize]) } else { s }
    };
    s.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect()
}

#[derive(Clone, Debug, Default)]
pub struct Match {
    pub entry: Entry,
    pub found: Found,
    pub custom: bool,
    /// It is not on this PC any more: only its copies are.
    pub gone: bool,
}
/// Steam id first, then the install folder's name, then the game's name.
pub fn matches(index: &[Entry], installed: Vec<Found>) -> Vec<Match> {
    let (mut id, mut dir, mut name) = (HashMap::new(), HashMap::new(), HashMap::new());
    for e in index {
        if let Some(s) = e.steam {
            id.insert(s.to_string(), e);
        }
        for d in &e.dirs {
            dir.insert(name_key(d), e);
        }
        name.insert(name_key(&e.name), e);
    }
    let mut seen = HashSet::new();
    installed.into_iter().filter_map(|f| {
        let folder = name_key(&f.dir.file_name().unwrap_or_default().to_string_lossy());
        // a name with no Latin letters gives an empty key, which would match anything
        let by = |m: &HashMap<String, &Entry>, k: String| if k.is_empty() { None } else { m.get(&k).map(|e| (*e).clone()) };
        let e = by(&id, f.app_id.clone()).or_else(|| by(&dir, folder)).or_else(|| by(&name, name_key(&f.name)))?;
        seen.insert(e.name.clone()).then_some(Match { entry: e, found: f, ..Default::default() })
    }).collect()
}

// ---------------------------------------------------------------------- paths
/// Real path (it may keep wildcards) of a template, or nothing when a part of it is unknown here.
pub fn resolve(template: &str, g: &Found) -> Option<String> {
    static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new("<[A-Za-z]+>").expect("fixed pattern"));
    let home = var("USERPROFILE");
    let mut known = true;
    let out = PART.replace_all(template, |c: &regex::Captures| {
        let v = match &c[0] {
            "<home>" => home.clone(),
            "<winAppData>" => var("APPDATA"),
            "<winLocalAppData>" => var("LOCALAPPDATA"),
            "<winLocalAppDataLow>" => known_folder(Known::LocalLow).display().to_string(),
            "<winDocuments>" => known_folder(Known::Documents).display().to_string(),
            "<winPublic>" => var("PUBLIC"),
            "<winProgramData>" => var("ProgramData"),
            "<winDir>" => var("windir"),
            "<osUserName>" => var("USERNAME"),
            "<base>" => g.dir.display().to_string(),
            "<game>" => g.dir.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            // Steam keeps cloud saves in its main folder, whatever library the game is in
            "<root>" if template.contains("userdata") => crate::steam::root().map(|p| p.display().to_string()).unwrap_or_default(),
            "<root>" if g.store == "Steam" => g.dir.ancestors().nth(3).map(|p| p.display().to_string()).unwrap_or_default(),
            "<storeUserId>" => "*".into(),
            "<storeGameId>" => g.app_id.clone(),
            _ => String::new(),
        };
        known &= !v.is_empty();
        v.trim_end_matches(['\\', '/']).to_string()
    });
    let p = out.replace('/', "\\");
    // a template that climbs or that names a whole drive is not a save folder
    let sane = Path::new(&p).is_absolute() && !p.split('\\').any(|s| s == "..") && p.split('\\').filter(|s| !s.is_empty()).count() > 1;
    (known && sane).then(|| p.split('\\').filter(|s| *s != ".").collect::<Vec<_>>().join("\\"))
}
/// Part before the first wildcard.
fn prefix(p: &str) -> String {
    p.split('\\').take_while(|s| !s.contains(['*', '?'])).collect::<Vec<_>>().join("\\")
}
fn template_prefix(t: &str) -> String {
    prefix(&t.replace("<storeUserId>", "*").replace('/', "\\"))
}
fn wild(pat: &str) -> Regex {
    let p = regex::escape(pat).replace(r"\*", ".*").replace(r"\?", ".");
    Regex::new(&format!("(?i)^{p}$")).expect("escaped")
}
const MOST: usize = 100_000;
/// What a folder holds. One that is there and does not open is told in `short`: a copy without it is not the save.
fn entries(dir: &Path, short: &mut Option<Fail>) -> Vec<std::fs::DirEntry> {
    std::fs::read_dir(dir).and_then(Iterator::collect).unwrap_or_else(|e: std::io::Error| {
        if std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
            short.get_or_insert_with(|| fail("Uma pasta dos saves não abre, e a cópia ficaria incompleta:", "A folder of the saves does not open, and the copy would be incomplete:").with(format!("{}: {e}", dir.display())));
        }
        vec![]
    })
}
/// Existing files of a pattern, and why some were left out. Links met on the way are never entered.
pub fn expand(pattern: &str) -> (Vec<PathBuf>, Option<Fail>) {
    fn tree(p: &Path, depth: usize, out: &mut Vec<PathBuf>, short: &mut Option<Fail>) {
        let Ok(m) = (if depth == 0 { std::fs::metadata(p) } else { std::fs::symlink_metadata(p) }) else { return };
        if depth > 0 && fsx::is_link(&m) {
            return;
        }
        if out.len() >= MOST || depth > 40 {
            short.get_or_insert_with(|| fail("Esta pasta tem arquivos demais para um save, e a cópia ficaria incompleta. Escolha só a pasta dos saves.", "This folder has too many files for a save, and the copy would be incomplete. Choose only the saves' folder."));
        } else if m.is_file() {
            out.push(p.into());
        } else if m.is_dir() {
            for e in entries(p, short) {
                tree(&e.path(), depth + 1, out, short);
            }
        }
    }
    fn walk(base: &Path, parts: &[&str], deep: usize, out: &mut Vec<PathBuf>, short: &mut Option<Fail>) {
        let Some((seg, rest)) = parts.split_first() else { return tree(base, 0, out, short) };
        if out.len() >= MOST {
            return;
        }
        if *seg == "**" {
            walk(base, rest, 0, out, short);
            if deep < 16 {
                for e in entries(base, short).into_iter().filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && !fsx::is_link(&m))) {
                    walk(&e.path(), parts, deep + 1, out, short);
                }
            }
        } else if seg.contains(['*', '?']) {
            let r = wild(seg);
            for e in entries(base, short).into_iter().filter(|e| r.is_match(&e.file_name().to_string_lossy())) {
                walk(&e.path(), rest, 0, out, short);
            }
        } else {
            walk(&if base.as_os_str().is_empty() { PathBuf::from(format!("{seg}\\")) } else { base.join(seg) }, rest, 0, out, short);
        }
    }
    let (mut out, mut short) = (vec![], None);
    let parts: Vec<&str> = pattern.split('\\').filter(|s| !s.is_empty()).collect();
    // a folder of the network starts at its computer and share
    let (base, rest) = match &parts[..] {
        [pc, share, rest @ ..] if pattern.starts_with(r"\\") => (PathBuf::from(format!(r"\\{pc}\{share}\")), rest),
        all => (PathBuf::new(), all),
    };
    walk(&base, rest, 0, &mut out, &mut short);
    let mut seen = HashSet::new();
    out.retain(|p| seen.insert(fsx::key(p)));
    (out, short)
}

struct Source {
    file: PathBuf,
    template: String,
    rel: String,
}
/// The files of the saves as they are now, and why some are missing.
fn collect(m: &Match, s: &Settings) -> (Vec<Source>, Option<Fail>) {
    // the copies may be inside a folder of saves, and saves inside the folder of the copies
    let root = fsx::key(&s.backup_root);
    let copy = |f: &Path| fsx::inside(f, Path::new(&s.backup_root)) && fsx::key(f)[root.len() + 1..].split('\\').nth(1).is_some_and(|v| is_id(v) || v == ".new");
    let (mut v, mut seen, mut short) = (vec![], HashSet::new(), None);
    for t in &m.entry.files {
        let Some(p) = resolve(t, &m.found) else { continue };
        let (mut real, mut tpl) = (prefix(&p), template_prefix(t));
        let (files, cut) = expand(&p);
        short = short.or(cut);
        for f in files.into_iter().filter(|f| !copy(f)) {
            if fsx::key(&f) == fsx::key(&real) {
                // the template names one file: what is stored needs its name, so the folder is the prefix
                real = real.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or(real);
                tpl = tpl.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or(tpl);
            }
            if let (Ok(rel), true) = (f.strip_prefix(format!("{real}\\")), seen.insert(fsx::key(&f))) {
                v.push(Source { template: tpl.clone(), rel: rel.display().to_string(), file: f.clone() });
            }
        }
    }
    (v, short)
}

// ------------------------------------------------------------------- versions
/// `backup.json`, readable by both editions.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Info {
    pub game: String,
    pub at: f64,
    pub label: String,
    pub fingerprint: String,
    pub registry_fingerprint: String,
    pub bytes: f64,
    pub groups: Vec<String>,
    pub files: Vec<Stored>,
    pub registry: Vec<RegStored>,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Stored {
    pub prefix_template: String,
    pub rel: String,
    pub size: f64,
    pub mtime: f64,
    pub sha256: String,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct RegStored {
    pub key: String,
    pub file: String,
}
#[derive(Clone, Debug)]
pub struct Version {
    pub id: String,
    pub info: Info,
}

fn safe_name(s: &str) -> String {
    let n: String = s.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).take(100).collect();
    let n = n.trim_end_matches(['.', ' ']);
    let stem = n.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    // Windows keeps these names for devices, with or without an extension
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&&*stem) || ["COM", "LPT"].iter().any(|d| stem.strip_prefix(d).is_some_and(|x| x.len() == 1 && x.bytes().all(|b| b.is_ascii_digit())));
    if n.is_empty() { "game".into() } else if device { format!("_{n}") } else { n.into() }
}
/// The disk of the copies, when it is not connected: nothing found there says nothing.
pub fn away(s: &Settings) -> Option<PathBuf> {
    Path::new(&s.backup_root).ancestors().last().filter(|d| !d.is_dir()).map(PathBuf::from)
}
fn connected(s: &Settings) -> Res<()> {
    away(s).map_or(Ok(()), |d| Err(fail("O disco das cópias não está ligado. Ligue-o, ou troque a Pasta das cópias:", "The disk of the copies is not connected. Connect it, or change the Backup folder:").with(d.display())))
}
pub fn game_dir(s: &Settings, name: &str) -> PathBuf {
    Path::new(&s.backup_root).join(safe_name(name))
}
/// `20260131-235959` or, twice in one second, `20260131-235959-2`.
fn is_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 15 && b[..8].iter().all(u8::is_ascii_digit) && b[8] == b'-' && b[9..15].iter().all(u8::is_ascii_digit) && (b.len() == 15 || (b[15] == b'-' && b.len() > 16 && b[16..].iter().all(u8::is_ascii_digit)))
}
/// Newest first.
pub fn versions(s: &Settings, name: &str) -> Vec<Version> {
    let d = game_dir(s, name);
    let mut v: Vec<Version> = std::fs::read_dir(&d).into_iter().flatten().flatten().filter_map(|e| {
        let id = e.file_name().to_string_lossy().into_owned();
        let info = serde_json::from_slice(&std::fs::read(e.path().join("backup.json")).ok().filter(|_| is_id(&id))?).ok()?;
        Some(Version { id, info })
    }).collect();
    let order = |v: &Version| (v.info.at as i64, v.id.get(16..).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0));
    v.sort_by_key(|v| std::cmp::Reverse(order(v)));
    v
}

pub enum Done {
    /// The game has not saved anything yet, or its save place is not known.
    Nothing,
    Same,
    New { files: usize, bytes: f64 },
}

/// One at a time. An error of the program in the last one does not close the door for ever.
fn one_at_a_time() -> Res<std::sync::MutexGuard<'static, ()>> {
    use std::sync::TryLockError::*;
    match BUSY.try_lock() {
        Ok(g) => Ok(g),
        Err(Poisoned(e)) => Ok(e.into_inner()),
        Err(WouldBlock) => Err(fail("Outro backup está em andamento.", "Another backup is running.")),
    }
}
pub fn backup(m: &Match, s: &Settings, label: &str) -> Res<Done> {
    let _one = one_at_a_time()?;
    store(m, s, label)
}

fn store(m: &Match, s: &Settings, label: &str) -> Res<Done> {
    let (src, short) = collect(m, s);
    if let Some(e) = short {
        return Err(e);
    }
    keep(m, s, label, src).map(|x| x.0)
}
/// Also the version that has these files now.
fn keep(m: &Match, s: &Settings, label: &str, src: Vec<Source>) -> Res<(Done, Option<String>)> {
    connected(s)?;
    if src.is_empty() && m.entry.registry.is_empty() {
        return Ok((Done::Nothing, None));
    }
    let dir = game_dir(s, &m.entry.name);
    let stage = dir.join(".new"); // becomes a version only when complete
    fsx::wipe(&stage)?;
    std::fs::create_dir_all(&stage)?;
    let r = fill(m, s, label, src, &dir, &stage);
    let _ = fsx::wipe(&stage);
    if !matches!(r, Ok((Done::New { .. }, _))) {
        let _ = std::fs::remove_dir(&dir); // only when nothing else is in it
    }
    r
}
fn fill(m: &Match, s: &Settings, label: &str, src: Vec<Source>, dir: &Path, stage: &Path) -> Res<(Done, Option<String>)> {
    use std::os::windows::fs::MetadataExt;
    let mut i = Info { game: m.entry.name.clone(), at: fsx::now_ms() as f64, label: label.into(), ..Default::default() };
    for f in &src {
        let g = i.groups.iter().position(|g| *g == f.template).unwrap_or_else(|| {
            i.groups.push(f.template.clone());
            i.groups.len() - 1
        });
        let to = stage.join("files").join(g.to_string()).join(&f.rel);
        std::fs::create_dir_all(to.parent().expect("a file has a folder"))?;
        let err = |e: std::io::Error| fail("Não foi possível copiar um save:", "Could not copy a save:").with(format!("{}: {e}", f.file.display()));
        let md = std::fs::metadata(&f.file).map_err(err)?;
        fsx::step();
        std::fs::copy(&f.file, &to).map_err(err)?;
        // the hash is of the copy: what was written is what a restore will check
        let sha256 = web::sha256_file(&to)?;
        if md.len() != std::fs::metadata(&to)?.len() || sha256 != web::sha256_file(&f.file).map_err(err)? {
            return Err(fail("Um save mudou durante a cópia. Feche o jogo e repita:", "A save changed while it was being copied. Close the game and repeat:").with(f.file.display()));
        }
        i.bytes += md.len() as f64;
        i.files.push(Stored { prefix_template: f.template.clone(), rel: f.rel.clone(), size: md.len() as f64, mtime: (md.last_write_time() / 10_000) as f64 - 11_644_473_600_000.0, sha256 });
    }
    let mut reg = sha2::Sha256::new();
    for (n, k) in m.entry.registry.iter().map(|k| k.replace('/', "\\")).enumerate() {
        let file = format!("registry-{n}.reg");
        if export(&k, &stage.join(&file))? {
            reg.update(std::fs::read(stage.join(&file))?);
            i.registry.push(RegStored { key: k, file });
        }
    }
    if i.files.is_empty() && i.registry.is_empty() {
        return Ok((Done::Nothing, None));
    }
    let hex = |h: sha2::Sha256| h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut lines: Vec<String> = i.files.iter().map(|f| format!("{}\0{}\0{}", f.prefix_template, f.rel, f.sha256)).collect();
    lines.sort();
    i.fingerprint = hex(sha2::Sha256::new_with_prefix(lines.join("\n")));
    i.registry_fingerprint = if i.registry.is_empty() { String::new() } else { hex(reg) };
    let old = versions(s, &m.entry.name);
    // a copy that is thrown away sooner does not stand for this one: it is made again
    let lasts = |l: &str| match l { "auto" => 0, SAFETY => 2, _ => 1 };
    if let Some(v) = old.into_iter().next().filter(|v| lasts(&v.info.label) >= lasts(label) && v.info.fingerprint == i.fingerprint && v.info.registry_fingerprint == i.registry_fingerprint) {
        let mut was = v.info;
        for f in &mut was.files {
            f.mtime = i.files.iter().find(|x| x.prefix_template == f.prefix_template && x.rel == f.rel).map_or(f.mtime, |x| x.mtime);
        }
        // without the new dates, only the page says that the game wrote something since
        let _ = write_info(&dir.join(&v.id), &was);
        return Ok((Done::Same, Some(v.id)));
    }
    write_info(stage, &i)?;
    let at = fsx::stamp();
    let id = std::iter::once(at.clone()).chain((2..).map(|n| format!("{at}-{n}"))).find(|x| !dir.join(x).exists()).expect("endless names");
    std::fs::rename(stage, dir.join(&id))?;
    if label != SAFETY {
        // copies made before a restore are never thrown away on their own, and automatic ones never push out the user's
        for v in versions(s, &m.entry.name).iter().filter(|v| v.info.label != SAFETY && (v.info.label == "auto") == (label == "auto")).skip(s.keep) {
            // the new copy is there: an old one that stays another day is no failure
            let _ = fsx::wipe(&dir.join(&v.id));
        }
    }
    Ok((Done::New { files: i.files.len(), bytes: i.bytes }, Some(id)))
}
fn write_info(dir: &Path, i: &Info) -> Res<()> {
    Ok(settings::write_atomic(&dir.join("backup.json"), &serde_json::to_vec_pretty(i).map_err(|e| e.to_string())?)?)
}
/// A key of this user into a file. False: a game that never ran has none, and that is not an error.
fn export(key: &str, to: &Path) -> Res<bool> {
    let there = key.split_once('\\').map(|k| RegKey::predef(HKEY_CURRENT_USER).open_subkey(k.1));
    if matches!(there, Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(false);
    }
    let mut c = proc::hidden(system("reg.exe"));
    c.args(["export", key]).arg(to).arg("/y");
    proc::output(c, Duration::from_secs(30)).map_err(|e| fail("Não foi possível copiar a parte do save que fica no registro do Windows:", "Could not copy the part of the save that is in the Windows registry:").with(e))?;
    Ok(true)
}
/// Puts a key back as it was in the copy, without what was written there since. The present one waits under another name
/// and comes back when Windows does not take the copy.
fn import(key: &str, from: &Path) -> Result<(), String> {
    let mut c = proc::hidden(system("reg.exe"));
    c.arg("import").arg(from);
    instead(key, || proc::output(c, Duration::from_secs(30)).map(|_| ()))
}
/// `write` makes the key again. When it stops in the middle, nothing of it stays.
fn instead(key: &str, write: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let (up, name) = key.trim_end_matches('\\').split_once('\\').and_then(|k| k.1.rsplit_once('\\')).ok_or("?")?;
    let up = RegKey::predef(HKEY_CURRENT_USER).create_subkey(up).map_err(text)?.0;
    let aside = format!("{name}.darkhub");
    let _ = up.delete_subkey_all(&aside); // of a restore that was cut short; its state is in the copy made before it
    let was = match up.rename_subkey(name, &aside) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        r => r.map(|()| true).map_err(text)?,
    };
    let r = write();
    if r.is_ok() {
        let _ = up.delete_subkey_all(&aside);
    } else {
        let _ = up.delete_subkey_all(name);
        if was {
            up.rename_subkey(&aside, name).map_err(text)?;
        }
    }
    r
}
fn system(exe: &str) -> PathBuf {
    PathBuf::from(var("windir")).join("System32").join(exe)
}

/// Where each stored file goes back to, whether the copy still has it or not. `None`: not a place a restore may write to.
pub fn targets(m: &Match, i: &Info, dir: &Path) -> Vec<(PathBuf, Option<PathBuf>, String)> {
    i.files.iter().map(|f| {
        let group = dir.join("files").join(i.groups.iter().position(|g| *g == f.prefix_template).unwrap_or(usize::MAX).to_string());
        // old Electron copies of a single-file save have no relative name: the template itself is the file
        let src = if f.rel.is_empty() { group.clone() } else { group.join(&f.rel) };
        let known = m.entry.files.iter().any(|t| {
            let p = template_prefix(t);
            p == f.prefix_template || p.rsplit_once('\\').is_some_and(|x| x.0 == f.prefix_template)
        });
        let to = resolve(&f.prefix_template, &m.found).filter(|_| known).and_then(|b| {
            let p = if f.rel.is_empty() { PathBuf::from(&b) } else { Path::new(&b).join(&f.rel) };
            (!p.to_string_lossy().contains(['*', '?']) && (f.rel.is_empty() || fsx::inside(&p, Path::new(&b)))).then_some(p)
        });
        let ok = fsx::inside(&src, &dir.join("files"));
        (src, to.filter(|_| ok), f.sha256.clone())
    }).collect()
}

/// A registry export that only writes under `key`, and deletes nothing.
pub fn reg_only(text: &str, key: &str) -> bool {
    let key = key.to_lowercase();
    let mut any = false;
    text.lines().map(str::trim).filter(|l| l.starts_with('[')).all(|l| {
        any = true;
        let k = l.trim_start_matches('[').trim_end_matches(']').to_lowercase();
        k == key || k.starts_with(&format!("{key}\\"))
    }) && any
}
fn reg_text(f: &Path) -> std::io::Result<String> {
    let b = std::fs::read(f)?;
    Ok(if b.starts_with(&[0xff, 0xfe]) { String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { String::from_utf8_lossy(&b).into_owned() })
}

/// Nothing of a copy has a place to go to.
pub fn lost() -> Fail {
    fail("Nada foi restaurado: o DarkHub não sabe onde este jogo guarda os saves neste PC. Se foi você que escolheu a pasta, adicione a mesma de novo. Se não, instale o jogo e tente de novo, ou abra a pasta das cópias e copie os arquivos à mão.", "Nothing was restored: DarkHub does not know where this game keeps its saves on this PC. If you chose the folder yourself, add the same one again. If not, install the game and try again, or open the folder of the copies and copy the files by hand.")
}
/// Folder of the program of a game that the person added, when it is in the library too.
fn program(name: &str) -> Option<PathBuf> {
    let l = library::get().ok()?;
    l.games.iter().find(|g| same_game(&g.name, name)).and_then(|g| Path::new(&g.exe_path).parent()).filter(|d| !fsx::shelf(d)).map(PathBuf::from)
}
/// Puts a version back. What is there now is saved first, so it can be undone; if that fails, nothing changes. One that
/// fails later, with a file that the game holds or a full disk, undoes what it did.
/// Saves created since are taken out too, or the game would mix both. Returns (restored, skipped, taken out).
pub fn restore(m: &Match, s: &Settings, id: &str) -> Res<(usize, usize, usize)> {
    let _one = one_at_a_time()?;
    connected(s)?;
    if let Some(d) = if m.custom { program(&m.entry.name) } else { Some(m.found.dir.clone()) } {
        fsx::close_game(&d)?;
    }
    let dir = game_dir(s, &m.entry.name).join(id);
    let info: Info = Some(id).filter(|i| is_id(i)).and_then(|_| serde_json::from_slice(&std::fs::read(dir.join("backup.json")).ok()?).ok()).ok_or_else(|| fail("Esta versão não pode ser lida.", "This version cannot be read."))?;
    let list = targets(m, &info, &dir);
    // everything is checked before the first file is written
    for (src, _, sha) in list.iter().filter(|t| t.1.is_some()) {
        if !src.is_file() || !sha.is_empty() && web::sha256_file(src)? != *sha {
            return Err(fail("Este backup está danificado. Nada foi restaurado:", "This backup is damaged. Nothing was restored:").with(src.display()));
        }
    }
    let mut regs = vec![];
    for r in info.registry.iter().filter(|r| hkcu(&r.key) && m.entry.registry.iter().any(|k| k.replace('/', "\\").eq_ignore_ascii_case(&r.key))) {
        let f = dir.join(Path::new(&r.file).file_name().unwrap_or_default());
        if !reg_only(&reg_text(&f)?, &r.key) {
            return Err(fail("O arquivo de registro deste backup mexe fora do lugar do jogo. Nada foi restaurado.", "The registry file of this backup reaches outside the game's place. Nothing was restored."));
        }
        regs.push((&r.key, f));
    }
    if regs.is_empty() && list.iter().all(|t| t.1.is_none()) {
        return Err(lost());
    }
    let (mut now, short) = collect(m, s);
    let unsaved = |detail: String| fail("Não foi possível guardar o estado atual, então nada foi restaurado.", "The current state could not be saved, so nothing was restored.").with(detail);
    if let Some(e) = short {
        return Err(unsaved(e.detail));
    }
    let known: HashSet<String> = now.iter().map(|f| fsx::key(&f.file)).collect();
    let saves = now.len();
    // the list of games may have changed since the copy: what is written over is kept too
    for (f, to) in info.files.iter().zip(&list).filter_map(|(f, t)| Some((f, t.1.as_ref()?))) {
        if to.is_file() && !known.contains(&fsx::key(to)) {
            let (template, rel) = if f.rel.is_empty() { f.prefix_template.rsplit_once('\\').unwrap_or_default() } else { (&*f.prefix_template, &*f.rel) };
            now.push(Source { file: to.clone(), template: template.into(), rel: rel.into() });
        }
    }
    let there: HashSet<String> = now.iter().map(|f| fsx::key(&f.file)).collect();
    // with a part of the version left out there is no telling what is new
    let back: HashSet<String> = list.iter().filter_map(|t| Some(fsx::key(t.1.as_ref()?))).collect();
    let whole = !list.is_empty() && list.iter().all(|t| t.1.is_some());
    let later: Vec<PathBuf> = now[..saves].iter().filter(|f| whole && info.groups.contains(&f.template) && !back.contains(&fsx::key(&f.file))).map(|f| f.file.clone()).collect();
    let safe = if now.is_empty() && regs.is_empty() { None } else { keep(m, s, SAFETY, now).map_err(|e| unsaved(e.detail))?.1 };
    let before = safe.and_then(|id| versions(s, &m.entry.name).into_iter().find(|v| v.id == id));

    let (mut n, mut made, mut keys) = (0, vec![], vec![]);
    let mut go = || -> Result<(), String> {
        for (src, to) in list.iter().filter_map(|t| Some((&t.0, t.1.as_ref()?))) {
            let bad = |e: std::io::Error| format!("{}: {e}", to.display());
            std::fs::create_dir_all(to.parent().expect("a file has a folder")).map_err(bad)?;
            if !there.contains(&fsx::key(to)) {
                made.push(to.clone());
            }
            // one that did not change is not touched: the game may even hold it
            if !(to.is_file() && web::sha256_file(src).ok().is_some_and(|h| web::sha256_file(to).is_ok_and(|now| now == h))) {
                fsx::pour(src, to).map_err(bad)?;
            }
            n += 1;
        }
        for f in &later {
            fsx::step();
            fsx::wipe(f).map_err(|e| format!("{}: {e}", f.display()))?;
        }
        for (key, f) in &regs {
            fsx::step();
            import(key, f)?;
            keys.push(key.to_string());
        }
        Ok(())
    };
    if let Err(e) = go() {
        let undone = undo(m, before.as_ref().map(|v| (&v.info, game_dir(s, &m.entry.name).join(&v.id))), &made, &keys);
        return Err(if undone { fail("A restauração falhou, e o que estava no jogo voltou a ser como era:", "The restore failed, and what was in the game is back as it was:") } else { fail("A restauração parou no meio. O estado anterior está guardado como “antes de restaurar”:", "The restore stopped midway. The previous state is kept as “before a restore”:") }.with(e));
    }
    Ok((n, list.len() - n, later.len()))
}
/// Takes back a restore that stopped: `before` is the copy made at its start, `made` the files that were not there, `keys`
/// the parts of the registry that were already changed. False: something did not go back.
fn undo(m: &Match, before: Option<(&Info, PathBuf)>, made: &[PathBuf], keys: &[String]) -> bool {
    let mut ok = made.iter().fold(true, |ok, f| fsx::wipe(f).is_ok() && ok);
    let list = before.as_ref().map(|(i, d)| targets(m, i, d)).unwrap_or_default();
    for (src, to, sha) in &list {
        // a file that the game holds did not change, and one that is as it was stays
        ok &= to.as_ref().is_some_and(|to| web::sha256_file(to).is_ok_and(|h| h == *sha) || to.parent().is_none_or(|d| std::fs::create_dir_all(d).is_ok()) && fsx::pour(src, to).is_ok());
    }
    for key in keys {
        let was = before.as_ref().and_then(|(i, d)| Some(d.join(&i.registry.iter().find(|r| r.key.eq_ignore_ascii_case(key))?.file)));
        ok &= match (was, key.split_once('\\')) {
            (Some(f), _) => import(key, &f).is_ok(),
            // it was not there
            (None, Some((_, k))) => RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(k).is_ok(),
            _ => false,
        };
    }
    ok
}

pub fn remove(s: &Settings, name: &str, id: &str) -> Res<()> {
    let _one = one_at_a_time()?;
    let d = game_dir(s, name).join(id);
    if !is_id(id) || !d.join("backup.json").is_file() {
        return Err(fail("Esta versão não existe mais.", "This version no longer exists."));
    }
    Ok(fsx::wipe(&d)?)
}
/// All the copies of a game, to the Recycle Bin. Where there is none (a USB drive), Windows asks before deleting for good.
pub fn recycle(s: &Settings, name: &str) -> Res<()> {
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::*;
    let _one = one_at_a_time()?;
    let d = game_dir(s, name);
    if versions(s, name).is_empty() {
        return Err(fail("Estas cópias não existem mais.", "These copies no longer exist."));
    }
    let bad = |e: String| fail("As cópias não foram para a Lixeira:", "The copies did not go to the Recycle Bin:").with(e);
    let at = d.clone();
    let r = std::thread::spawn(move || unsafe {
        // on its own thread; every object of COM dies before CoUninitialize
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let r = (|| {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING | FOFX_EARLYFAILURE | FOFX_RECYCLEONDELETE)?;
            let item: IShellItem = SHCreateItemFromParsingName(&windows::core::HSTRING::from(&*at), None)?;
            op.DeleteItem(&item, None)?;
            op.PerformOperations()
        })();
        CoUninitialize();
        r
    }).join();
    r.map_err(|_| bad(String::new()))?.map_err(|e| bad(e.message()))?;
    if d.exists() { Err(bad(d.display().to_string())) } else { Ok(()) }
}

#[derive(Clone, Default)]
pub struct Row {
    pub m: Match,
    /// The same game in the library, for its art and the name the person knows. Only these when it is not there.
    pub game: Game,
    pub files: usize,
    pub bytes: f64,
    /// The Windows registry has something of it.
    pub registry: bool,
    /// Folders with saves now.
    pub places: Vec<PathBuf>,
    /// Something was saved after the last copy.
    pub changed: bool,
    pub versions: Vec<Version>,
}
pub fn row(m: Match, s: &Settings) -> Row {
    let src = collect(&m, s).0;
    let versions = versions(s, &m.entry.name);
    let (mut bytes, mut changed, mut places) = (0.0, false, vec![]);
    let newest = versions.first().map(|v| &v.info);
    let kept: HashMap<(&str, &str), &Stored> = newest.iter().flat_map(|i| &i.files).map(|f| ((&*f.prefix_template, &*f.rel), f)).collect();
    for f in &src {
        if let Ok(d) = std::fs::metadata(&f.file) {
            bytes += d.len() as f64;
            let at = d.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_millis() as f64);
            // written after the copy, and not the very file that is in it: a clock that was wrong dates files in the future
            let same = kept.get(&(&*f.template, &*f.rel)).is_some_and(|k| k.size == d.len() as f64 && (k.mtime - at).abs() < 2000.0);
            changed |= !same && newest.is_some_and(|i| at > i.at + 2000.0);
        }
        // the folder without the part that is under it
        let top = f.file.ancestors().nth(Path::new(&f.rel).components().count()).map(PathBuf::from);
        places.extend(top.filter(|p| !places.contains(p)));
    }
    // all of them are of this user
    let registry = m.entry.registry.iter().filter_map(|k| k.split_once(['/', '\\'])).any(|k| RegKey::predef(HKEY_CURRENT_USER).open_subkey(k.1.replace('/', "\\")).is_ok());
    let same = |g: &&Game| fsx::inside(Path::new(&g.exe_path), &m.found.dir) || same_game(&g.name, &m.entry.name);
    let game = library::get().ok().and_then(|l| l.games.iter().find(same).cloned()).unwrap_or_else(|| Game { name: m.entry.name.clone(), steam_app_id: m.entry.steam.map(|s| s.to_string()).unwrap_or_default(), store: m.found.store.into(), ..Default::default() });
    Row { files: src.len(), bytes, registry, places, changed, versions, game, m }
}
/// Would share the same folder of backups, or is plainly the same game.
pub fn same_game(a: &str, b: &str) -> bool {
    safe_name(a).to_lowercase() == safe_name(b).to_lowercase() || (!name_key(a).is_empty() && name_key(a) == name_key(b))
}
/// The user's own folders: more places of a game already there, or a game by themselves.
fn with_custom(mut m: Vec<Match>, custom: &[Custom]) -> Vec<Match> {
    for c in custom {
        let files = c.paths.iter().map(|p| p.replace('\\', "/"));
        match m.iter_mut().find(|x| same_game(&x.entry.name, &c.name)) {
            Some(x) => x.entry.files.extend(files),
            None => m.push(Match { entry: Entry { name: c.name.clone(), files: files.collect(), ..Default::default() }, found: Found { name: c.name.clone(), ..Default::default() }, custom: true, gone: false }),
        }
    }
    m
}
/// The games whose copies are here and that are not in `there`, by the names of their folders. Where the saves of the ones
/// on the list go is still known.
fn gone(s: &Settings, index: &[Entry], there: &HashSet<String>) -> Vec<Match> {
    std::fs::read_dir(&s.backup_root).into_iter().flatten().flatten().filter_map(|d| {
        let dir = d.file_name().to_string_lossy().into_owned();
        if there.contains(&dir.to_lowercase()) {
            return None;
        }
        let name = versions(s, &dir).into_iter().next()?.info.game;
        // a folder that somebody renamed is only found by its own name
        let name = if safe_name(&name).to_lowercase() == dir.to_lowercase() { name } else { dir };
        let entry = index.iter().find(|e| e.name == name).cloned().unwrap_or_else(|| Entry { name: name.clone(), ..Default::default() });
        let app_id = entry.steam.map(|s| s.to_string()).unwrap_or_default();
        Some(Match { entry, found: Found { name, app_id, ..Default::default() }, custom: false, gone: true })
    }).collect()
}
/// Installed games with a known save place, then the ones that left copies behind, each one as soon as it was looked at; `tell` says false to end early. Returns how
/// many games the list knows. Without the list, the folders the person pointed to are still there.
pub fn scan(s: &Settings, force: bool, stage: &dyn Fn(bool), tell: impl Fn(Row) -> bool) -> Res<usize> {
    let index = list(force, stage);
    let here = with_custom(matches(index.as_deref().unwrap_or_default(), discover::known()), &s.custom);
    let there = here.iter().map(|m| safe_name(&m.entry.name).to_lowercase()).collect();
    // without the list, a game that is here would look gone
    if here.into_iter().all(|m| tell(row(m, s))) && let Ok(i) = &index {
        let _ = gone(s, i, &there).into_iter().all(|m| tell(row(m, s)));
    }
    index.map(|i| i.len())
}

/// The saves of one game of the library, when their place is known.
fn of(name: &str, exe: &Path, s: &Settings, index: &[Entry]) -> Option<Match> {
    // by the program first: the name in the library is the user's to change
    let all = discover::known();
    let one: Vec<Found> = all.iter().find(|f| fsx::inside(exe, &f.dir)).or_else(|| all.iter().find(|f| same_game(&f.name, name))).cloned().into_iter().collect();
    let m = matches(index, one);
    let own: Vec<Custom> = s.custom.iter().filter(|c| same_game(&c.name, name) || m.iter().any(|m| same_game(&c.name, &m.entry.name))).cloned().collect();
    with_custom(m, &own).into_iter().next()
}
/// A game opened from the library closed.
pub fn after_game(name: &str, exe: &Path) -> Res<Option<Done>> {
    let s = load();
    if !s.auto_on_exit {
        return Ok(None);
    }
    let index = list(false, &|_| {});
    match of(name, exe, &s, index.as_deref().unwrap_or_default()) {
        Some(m) => {
            let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner()); // nobody is there to try again: it waits for the one that is running
            store(&m, &s, "auto").map(Some)
        }
        None => index.map(|_| Some(Done::Nothing)),
    }
}
/// The list of games was read on this PC: without it, not knowing where a game keeps its saves says nothing.
pub fn listed() -> bool {
    settings::data_dir().join("saves-index.json").is_file()
}
/// The saves of one game of the library as they are now. Nothing is downloaded. None: nobody knows where they are.
pub fn one(name: &str, exe: &Path) -> Option<Row> {
    let s = load();
    Some(row(of(name, exe, &s, &settings::load::<Index>("saves-index").games)?, &s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;

    #[test]
    fn manifest() {
        let y = "Hollow Knight:\n  files:\n    <winLocalAppDataLow>/Team Cherry/Hollow Knight:\n      tags: [save]\n      when: [{os: windows}]\n    <xdgConfig>/x: {}\n    <home>/Library/x:\n      when: [{os: mac}]\n  installDir:\n    Hollow Knight: {}\n  registry:\n    HKEY_CURRENT_USER/Software/Team Cherry/Hollow Knight: {}\n    HKEY_CURRENT_USER/Software: {}\n    HKEY_LOCAL_MACHINE/Software/X: {}\n  steam:\n    id: 367520\n1954:\n  files:\n    <base>/saves:\n      when: []\nEmpty: {}\nNull:\n";
        let i = index(y).unwrap();
        assert_eq!(i.len(), 2);
        let h = i.iter().find(|e| e.name == "Hollow Knight").unwrap();
        assert_eq!((h.steam, h.files.len(), h.registry.len()), (Some(367520), 1, 1));
        let f = |n: &str, a: &str, d: &str| Found { name: n.into(), app_id: a.into(), dir: d.into(), ..Default::default() };
        let m = matches(&i, vec![f("x", "367520", r"C:\a"), f("Hollow Knight™", "", r"C:\b"), f("другая", "", r"C:\другая"), f("1954", "", r"D:\g\y")]);
        assert_eq!(m.iter().map(|m| m.entry.name.as_str()).collect::<Vec<_>>(), ["Hollow Knight", "1954"]);
    }
    #[test]
    fn own_folders_join_the_game() {
        let c = |n: &str, p: &str| Custom { name: n.into(), paths: vec![p.into()] };
        let listed = Match { entry: Entry { name: "Hollow Knight".into(), files: vec!["<base>/x".into()], ..Default::default() }, ..Default::default() };
        let m = with_custom(vec![listed], &[c("hollow knight", r"C:\a"), c("A: B", r"C:\b"), c("A? B", r"C:\c")]);
        assert_eq!(m.iter().map(|m| (m.entry.files.len(), m.custom)).collect::<Vec<_>>(), [(2, false), (2, true)]);
    }
    #[test]
    fn names() {
        assert_eq!(name_key("Pokémon™: Édition ﬁn"), "pokemoneditionfin");
        assert!(same_game("Hollow Knight™", "Hollow Knight") && same_game("Halo® ℠", "Halo"));
        // Windows keeps these for devices, whatever comes after the dot
        assert_eq!(["CON", "nul.exe", "Com1", "COM", "Console", "Lpt9 "].map(safe_name), ["_CON", "_nul.exe", "_Com1", "COM", "Console", "_Lpt9"]);
        assert!(is_id("20260131-235959") && is_id("20260131-235959-12") && !is_id("20260131-235959-") && !is_id(r"20260131-235959-2\..\x") && !is_id("..") && !is_id("20260131-235959x"));
        assert_eq!(safe_name("A: B?. "), "A_ B_");
    }
    #[test]
    fn templates() {
        let g = Found { dir: r"D:\Lib\steamapps\common\G".into(), store: "Steam", app_id: "10".into(), ..Default::default() };
        assert_eq!(resolve("<base>/./saves/*.sav", &g).unwrap(), r"D:\Lib\steamapps\common\G\saves\*.sav");
        assert_eq!(resolve("<root>/x/<storeGameId>", &g).unwrap(), r"D:\Lib\x\10");
        for bad in ["<unknown>/x", "<base>/../../x", "relative/x", "C:/"] {
            assert_eq!(resolve(bad, &g), None, "{bad}");
        }
        assert_eq!(template_prefix("<root>/userdata/<storeUserId>/10"), r"<root>\userdata");
    }
    #[test]
    fn registry_files_stay_in_their_place() {
        let k = r"HKEY_CURRENT_USER\Software\Game";
        assert!(reg_only("Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\Game\\Sub]\r\n\"a\"=\"[x]\"\r\n", k));
        assert!(!reg_only("[HKEY_CURRENT_USER\\Software\\Game]\n[HKEY_LOCAL_MACHINE\\X]", k));
        assert!(!reg_only("[HKEY_CURRENT_USER\\Software\\GameOther]", k) && !reg_only("[-HKEY_CURRENT_USER\\Software\\Game]", k) && !reg_only("", k));
    }

    #[test]
    fn versions_rotate_and_restore() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp("saves");
        let save = d.join("save");
        std::fs::create_dir_all(save.join("slot1")).unwrap();
        std::fs::write(save.join(r"slot1\a.sav"), b"one").unwrap();
        std::fs::write(d.join("single.dat"), b"alone").unwrap();
        let t = |p: PathBuf| p.display().to_string().replace('\\', "/");
        let m = Match { entry: Entry { name: "My: Game".into(), files: vec![t(save.join("**").join("*.sav")), t(d.join("single.dat"))], ..Default::default() }, custom: true, ..Default::default() };
        let s = Settings { backup_root: d.join("out").display().to_string(), keep: 2, ..Default::default() };
        assert!(matches!(backup(&m, &s, "").unwrap(), Done::New { files: 2, .. }));
        // a folder of saves with the copies inside: they are not saves, and a restore leaves them alone
        let wide = Match { entry: Entry { name: "Wide".into(), files: vec![t(d.clone())], ..Default::default() }, custom: true, ..Default::default() };
        assert!(matches!(backup(&wide, &s, "").unwrap(), Done::New { files: 2, .. }));
        let one = versions(&s, "Wide")[0].id.clone();
        std::fs::write(save.join(r"slot1\new.sav"), b"new").unwrap();
        assert!(matches!(backup(&wide, &s, "").unwrap(), Done::New { files: 3, .. }));
        assert_eq!(restore(&wide, &s, &one).unwrap(), (2, 0, 1));
        assert!(!save.join(r"slot1\new.sav").exists() && versions(&s, "Wide").len() == 3 && versions(&s, "My: Game").len() == 1);
        let first = versions(&s, "My: Game")[0].id.clone();
        assert!(matches!(backup(&m, &s, "").unwrap(), Done::Same));
        // the same folder by its address on the network, where this PC shares its disks with itself
        let net = d.display().to_string().replacen(':', "$", 1);
        if Path::new(&format!(r"\\localhost\{net}")).is_dir() {
            let far = Match { entry: Entry { name: "Far".into(), files: vec![format!("//localhost/{}/save", net.replace('\\', "/"))], ..Default::default() }, custom: true, ..Default::default() };
            assert!(matches!(backup(&far, &s, "").unwrap(), Done::New { files: 1, .. }));
        }
        std::fs::write(save.join(r"slot1\a.sav"), b"two").unwrap();
        std::fs::write(d.join("single.dat"), b"changed").unwrap();
        // some games write their saves read-only
        let mut only = std::fs::metadata(d.join("single.dat")).unwrap().permissions();
        only.set_readonly(true);
        std::fs::set_permissions(d.join("single.dat"), only).unwrap();
        // back to the first version: single-file saves too, and the present one is kept
        std::fs::write(save.join(r"slot1\b.sav"), b"made later").unwrap();
        std::fs::write(save.join(r"slot1\b.txt"), b"not a save").unwrap();
        assert_eq!(restore(&m, &s, &first).unwrap(), (2, 0, 1));
        assert!(!save.join(r"slot1\b.sav").exists() && save.join(r"slot1\b.txt").exists());
        assert_eq!(std::fs::read(save.join(r"slot1\a.sav")).unwrap(), b"one");
        assert_eq!(std::fs::read(d.join("single.dat")).unwrap(), b"alone");
        let v = versions(&s, "My: Game");
        assert!(v.len() == 2 && v[0].info.label == SAFETY);
        restore(&m, &s, &v[0].id.clone()).unwrap();
        assert_eq!(std::fs::read(save.join(r"slot1\a.sav")).unwrap(), b"two");
        assert_eq!(std::fs::read(save.join(r"slot1\b.sav")).unwrap(), b"made later");
        for i in 0..4 {
            std::fs::write(save.join(r"slot1\a.sav"), format!("v{i}")).unwrap();
            backup(&m, &s, "").unwrap();
        }
        let v = versions(&s, "My: Game");
        assert_eq!(v.iter().filter(|v| v.info.label != SAFETY).count(), 2);
        // automatic copies have their own turn
        for i in 0..4 {
            std::fs::write(save.join(r"slot1\a.sav"), format!("auto{i}")).unwrap();
            backup(&m, &s, "auto").unwrap();
        }
        let kinds = |l: &str| versions(&s, "My: Game").iter().filter(|v| v.info.label == l).count();
        assert_eq!((kinds("auto"), kinds("")), (2, 2));
        // the newest version already has the present state, but it can be rotated away: the safety copy is made anyway
        restore(&m, &s, &v[1].id.clone()).unwrap();
        assert!(versions(&s, "My: Game")[0].info.label == SAFETY);
        // damaged copy: refused before anything is written
        let good = v.iter().find(|v| v.info.label != SAFETY).unwrap();
        let info = &good.info;
        let (src, _, _) = targets(&m, info, &game_dir(&s, "My: Game").join(&good.id)).into_iter().find(|t| t.0.ends_with("a.sav")).unwrap();
        std::fs::write(src, b"bad").unwrap();
        let before = std::fs::read(save.join(r"slot1\a.sav")).unwrap();
        assert!(restore(&m, &s, &good.id).unwrap_err().en.contains("damaged"));
        assert_eq!(std::fs::read(save.join(r"slot1\a.sav")).unwrap(), before);
        // one that lost a file is refused too, and so is one without a place: nothing is mixed
        let (src, _, _) = targets(&m, info, &game_dir(&s, "My: Game").join(&good.id)).into_iter().find(|t| t.0.ends_with("a.sav")).unwrap();
        std::fs::remove_file(src).unwrap();
        assert!(restore(&m, &s, &good.id).unwrap_err().en.contains("damaged"));
        let nowhere = Match { entry: Entry { name: "My: Game".into(), ..Default::default() }, ..Default::default() };
        assert_eq!(restore(&nowhere, &s, &good.id).unwrap_err(), lost());
        assert_eq!(std::fs::read(save.join(r"slot1\a.sav")).unwrap(), before);
        // crafted records do not reach outside
        let mut evil = info.clone();
        evil.files[0].rel = r"..\..\evil.txt".into();
        evil.files[1].prefix_template = r"C:\Windows".into();
        assert!(targets(&m, &evil, &game_dir(&s, "My: Game").join(&good.id)).iter().take(2).all(|t| t.1.is_none()));
        remove(&s, "My: Game", &good.id).unwrap();
        assert!(remove(&s, "My: Game", "..").is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Files, with what is in them, under a folder.
    fn all(d: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut v: Vec<_> = expand(&d.display().to_string()).0.into_iter().map(|p| (p.clone(), std::fs::read(p).unwrap())).collect();
        v.sort();
        v
    }
    /// A game with two slots, a copy of them, and what they are now.
    fn played(name: &str) -> (PathBuf, PathBuf, Match, Settings, String) {
        let d = temp(name);
        let save = d.join("save");
        std::fs::create_dir_all(save.join("slot")).unwrap();
        for (f, b) in [("a.sav", "a1"), ("m.sav", "m1"), (r"slot\z.sav", "z1")] {
            std::fs::write(save.join(f), b).unwrap();
        }
        let m = Match { entry: Entry { name: "Played".into(), files: vec![save.display().to_string()], ..Default::default() }, custom: true, ..Default::default() };
        let s = Settings { backup_root: d.join("out").display().to_string(), ..Default::default() };
        backup(&m, &s, "").unwrap();
        let id = versions(&s, "Played")[0].id.clone();
        for (f, b) in [("a.sav", "a two"), ("m.sav", "m two"), (r"slot\z.sav", "z two"), ("later.sav", "later")] {
            std::fs::write(save.join(f), b).unwrap();
        }
        (d, save, m, s, id)
    }
    /// The game still holds one of its files: what was already put back goes away again.
    #[test]
    fn a_restore_that_fails_leaves_the_game_as_it_was() {
        use std::os::windows::fs::OpenOptionsExt;
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let (d, save, m, s, id) = played("saves-held");
        std::fs::remove_file(save.join("a.sav")).unwrap(); // it would be made again
        let now = all(&save);
        for f in ["m.sav", r"slot\z.sav", "later.sav"] {
            let hold = std::fs::OpenOptions::new().read(true).share_mode(1).open(save.join(f)).unwrap();
            let e = restore(&m, &s, &id).unwrap_err();
            assert!(all(&save) == now, "{f}: {:?}", all(&save));
            assert!(e.detail.contains(f) && e.en.contains("back as it was"), "{e:?}");
            drop(hold);
        }
        assert_eq!(restore(&m, &s, &id).unwrap(), (3, 0, 1));
        std::fs::remove_dir_all(d).unwrap();
    }
    /// The PC goes off at every step of a restore: the copy made before it gives back the exact files.
    #[test]
    fn cut_at_any_moment_a_restore_can_be_undone() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        for n in 0.. {
            let (d, save, m, s, id) = played("saves-cut");
            let now = all(&save);
            let cut = fsx::cut::at(n, || restore(&m, &s, &id).unwrap());
            let v = versions(&s, "Played");
            // nothing was changed before that copy was whole
            if v[0].info.label == SAFETY {
                restore(&m, &s, &v[0].id).unwrap();
            }
            assert!(all(&save) == now, "{n}: {:?}", all(&save));
            // and the first one is still good
            restore(&m, &s, &id).unwrap();
            assert_eq!(std::fs::read(save.join(r"slot\z.sav")).unwrap(), b"z1");
            std::fs::remove_dir_all(d).unwrap();
            if !cut {
                assert!(n > 4);
                break;
            }
        }
    }
    /// The list of games changed: a file that a restore writes over is not among the saves of now, and is kept all the same.
    #[test]
    fn what_a_restore_writes_over_is_kept_before() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let (d, save, mut m, s, id) = played("saves-hidden");
        m.entry.files = vec![format!(r"{}\*.dat", save.display()), format!(r"{}\a.sav", save.display())];
        let now = all(&save);
        restore(&m, &s, &id).unwrap();
        assert_eq!(std::fs::read(save.join("m.sav")).unwrap(), b"m1");
        let v = versions(&s, "Played");
        assert_eq!(v[0].info.label, SAFETY);
        restore(&m, &s, &v[0].id).unwrap();
        assert!(all(&save) == now, "{:?}", all(&save));
        std::fs::remove_dir_all(d).unwrap();
    }
    /// A game that writes the same save again did not change it, and one from the future is not always new.
    #[test]
    fn the_same_save_written_again_is_up_to_date() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let (d, save, m, s, _) = played("saves-again");
        let date = |hours: u64| std::fs::File::options().write(true).open(save.join("a.sav")).unwrap().set_modified(std::time::SystemTime::now() + Duration::from_secs(hours * 3600)).unwrap();
        backup(&m, &s, "").unwrap();
        assert!(!row(m.clone(), &s).changed);
        date(2);
        assert!(row(m.clone(), &s).changed);
        assert!(matches!(backup(&m, &s, "").unwrap(), Done::Same));
        assert!(!row(m.clone(), &s).changed, "looked at, and the same");
        std::fs::write(save.join("a.sav"), b"three").unwrap();
        date(5);
        assert!(matches!(backup(&m, &s, "").unwrap(), Done::New { .. }) && !row(m.clone(), &s).changed);
        std::fs::write(save.join("a.sav"), b"four!").unwrap();
        date(6);
        assert!(row(m, &s).changed);
        std::fs::remove_dir_all(d).unwrap();
    }
    /// Hidden files are saves too: Windows does not let a copy go over them as they are.
    #[test]
    fn hidden_saves_come_back_and_stay_hidden() {
        use std::os::windows::fs::MetadataExt;
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let (d, save, m, s, id) = played("saves-hid ção 🎮");
        let f = save.join("m.sav");
        assert!(proc::hidden(system("attrib.exe")).args(["+h", "+s"]).arg(&f).status().unwrap().success());
        assert_eq!(restore(&m, &s, &id).unwrap(), (3, 0, 1));
        assert_eq!(std::fs::read(&f).unwrap(), b"m1");
        // back to the one that was hidden
        restore(&m, &s, &versions(&s, "Played")[0].id).unwrap();
        assert!(std::fs::read(&f).unwrap() == b"m two" && std::fs::metadata(&f).unwrap().file_attributes() & 6 == 6);
        fsx::wipe(&d).unwrap();
    }
    /// The program died while it made a copy: the next one does not find the door closed.
    #[test]
    fn an_error_in_a_copy_does_not_stop_the_next() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let _ = std::thread::spawn(|| {
            let _g = BUSY.lock().unwrap_or_else(|e| e.into_inner());
            std::panic::resume_unwind(Box::new(()))
        }).join();
        assert!(BUSY.is_poisoned());
        let _g = one_at_a_time().unwrap();
        assert!(one_at_a_time().is_err());
    }
    /// A game added by hand that the library knows, and that is open: nothing is put back under it.
    #[test]
    fn a_game_added_by_hand_that_is_open_is_told() {
        let _game = crate::testing::ONE_GAME.lock().unwrap_or_else(|e| e.into_inner());
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let (d, save, mut m, s, id) = played("saves-open");
        let name = "Aberto à mão 7731";
        m.entry.name = name.into();
        std::fs::rename(game_dir(&s, "Played"), game_dir(&s, name)).unwrap();
        let exe = d.join(r"prog\opened.exe");
        std::fs::create_dir_all(d.join("prog")).unwrap();
        std::fs::copy(system("ping.exe"), &exe).unwrap();
        library::change(|l| l.upsert(Game::from_exe(name, &exe))).unwrap();
        let mut c = proc::hidden(&exe).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let now = all(&save);
        let r = restore(&m, &s, &id);
        let same = all(&save) == now;
        c.kill().unwrap();
        c.wait().unwrap();
        let after = restore(&m, &s, &id);
        library::change(|l| { l.games.retain(|g| g.name != name); Ok(()) }).unwrap();
        assert!(r.is_err_and(|e| e.detail.contains("opened.exe")) && same && after.is_ok(), "{after:?}");
        let _ = (0..50).any(|_| fsx::wipe(&d).is_ok() || { std::thread::sleep(Duration::from_millis(50)); false });
    }
    /// Copies of read-only saves leave the disk when they have to.
    #[test]
    fn copies_of_read_only_saves_can_be_deleted() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let (d, save, m, s, _) = played("saves-ro");
        let mut p = std::fs::metadata(save.join("a.sav")).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(save.join("a.sav"), p).unwrap();
        let s = Settings { keep: 1, ..s };
        for i in 0..3 {
            std::fs::write(save.join("m.sav"), format!("{i}")).unwrap();
            backup(&m, &s, "").unwrap();
        }
        let v = versions(&s, "Played");
        assert_eq!(v.len(), 1);
        remove(&s, "Played", &v[0].id).unwrap();
        assert!(versions(&s, "Played").is_empty());
        fsx::wipe(&d).unwrap();
    }

    #[test]
    fn a_folder_that_does_not_open_stops_the_copy() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp("saves-closed");
        let shut = d.join(r"save\slot");
        std::fs::create_dir_all(&shut).unwrap();
        std::fs::write(d.join(r"save\a.sav"), b"a").unwrap();
        std::fs::write(shut.join("b.sav"), b"b").unwrap();
        let m = Match { entry: Entry { name: "Shut".into(), files: vec![d.join("save").display().to_string()], ..Default::default() }, custom: true, ..Default::default() };
        let s = Settings { backup_root: d.join("out").display().to_string(), ..Default::default() };
        // everybody, by its number: the name is another one in each language
        let acl = |a: [&str; 2]| assert!(proc::hidden(system("icacls.exe")).arg(&shut).args(a).output().unwrap().status.success());
        acl(["/deny", "*S-1-1-0:(RD)"]);
        let r = backup(&m, &s, "");
        acl(["/remove:d", "*S-1-1-0"]);
        assert!(r.is_err_and(|e| e.detail.contains("slot")) && !d.join("out").join("Shut").exists());
        assert!(matches!(backup(&m, &s, "").unwrap(), Done::New { files: 2, .. }));
        // what is there now cannot be seen, and so not kept: a restore does not go over it
        std::fs::remove_file(d.join(r"save\a.sav")).unwrap();
        std::fs::write(shut.join("b.sav"), b"later").unwrap();
        acl(["/deny", "*S-1-1-0:(RD)"]);
        let r = restore(&m, &s, &versions(&s, "Shut")[0].id);
        acl(["/remove:d", "*S-1-1-0"]);
        assert!(r.is_err_and(|e| e.detail.contains("slot")) && std::fs::read(shut.join("b.sav")).unwrap() == b"later");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn the_registry_goes_back_as_it_was() {
        let d = temp("saves-reg");
        let top = format!(r"Software\DarkHubNativeTest{}saves", std::process::id());
        let key = format!(r"HKEY_CURRENT_USER\{top}\Game");
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let f = d.join("a.reg");
        let none = export(&key, &f);
        let k = hkcu.create_subkey(format!(r"{top}\Game")).unwrap().0;
        k.set_value("level", &1u32).unwrap();
        let (kept, no_place) = (export(&key, &f), export(&key, &d.join(r"no\a.reg")));
        k.set_value("level", &2u32).unwrap();
        k.set_value("later", &1u32).unwrap();
        k.create_subkey("later too").unwrap();
        std::fs::write(d.join("bad.reg"), "nothing").unwrap();
        let bad = import(&key, &d.join("bad.reg"));
        let read = |n: &str| hkcu.open_subkey(format!(r"{top}\Game")).unwrap().get_value::<u32, _>(n).ok();
        let same = (read("level"), read("later"));
        let good = import(&key, &f);
        let now = (read("level"), read("later"), hkcu.open_subkey(&top).unwrap().enum_keys().count());
        // Windows stops after a part of it was written: what was there stays, and where there was nothing there is nothing
        let cut = |n: &str| instead(&format!(r"HKEY_CURRENT_USER\{top}\{n}"), || {
            hkcu.create_subkey(format!(r"{top}\{n}")).unwrap().0.set_value("level", &9u32).unwrap();
            Err("cut".into())
        });
        assert!(cut("Game").is_err() && cut("Never").is_err());
        let after = (read("level"), hkcu.open_subkey(&top).unwrap().enum_keys().count());
        hkcu.delete_subkey_all(&top).unwrap();
        assert!(!none.unwrap() && kept.unwrap() && no_place.is_err() && bad.is_err() && good.is_ok());
        assert_eq!((same, now, after), ((Some(2), Some(1)), (Some(1), None, 1), (Some(1), 1)));
        std::fs::remove_dir_all(d).unwrap();
    }
    /// A restore that stops after it touched the registry: the key that was there has its values again, the other one goes.
    #[test]
    fn what_a_restore_did_to_the_registry_is_taken_back() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp("saves-reg-back");
        let top = format!(r"Software\DarkHubNativeTest{}back", std::process::id());
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let keys: Vec<String> = ["Was", "New"].iter().map(|n| format!(r"HKEY_CURRENT_USER\{top}\{n}")).collect();
        let was = hkcu.create_subkey(format!(r"{top}\Was")).unwrap().0;
        was.set_value("level", &1u32).unwrap();
        let m = Match { entry: Entry { name: "Reg".into(), registry: keys.clone(), ..Default::default() }, custom: true, ..Default::default() };
        let s = Settings { backup_root: d.join("out").display().to_string(), ..Default::default() };
        let id = keep(&m, &s, SAFETY, vec![]).map(|x| x.1.unwrap());
        // what the restore did before it stopped
        was.set_value("level", &2u32).unwrap();
        hkcu.create_subkey(format!(r"{top}\New")).unwrap().0.set_value("level", &2u32).unwrap();
        let v = versions(&s, "Reg");
        let ok = undo(&m, v.first().map(|v| (&v.info, game_dir(&s, "Reg").join(&v.id))), &[], &keys);
        let now = (hkcu.open_subkey(format!(r"{top}\Was")).and_then(|k| k.get_value::<u32, _>("level")).ok(), hkcu.open_subkey(format!(r"{top}\New")).is_ok());
        hkcu.delete_subkey_all(&top).unwrap();
        assert!(id.is_ok_and(|id| id == v[0].id) && ok);
        assert_eq!(now, (Some(1), false));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn copies_of_games_that_left_are_still_found() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp("saves-gone");
        let save = d.join("save");
        std::fs::create_dir_all(&save).unwrap();
        std::fs::write(save.join("a.sav"), b"one").unwrap();
        let s = Settings { backup_root: d.join("out").display().to_string(), ..Default::default() };
        let e = |n: &str| Entry { name: n.into(), steam: Some(7), files: vec![save.display().to_string()], ..Default::default() };
        for n in ["Here", "Left: Two", "Unknown"] {
            backup(&Match { entry: e(n), custom: true, ..Default::default() }, &s, "").unwrap();
        }
        std::fs::create_dir_all(d.join(r"out\Photos")).unwrap();
        let mut v = gone(&s, &[e("Here"), e("Left: Two")], &["here".to_string()].into());
        v.sort_by_key(|m| m.entry.name.clone());
        assert_eq!(v.iter().map(|m| (m.entry.name.as_str(), m.entry.files.len(), m.found.app_id.as_str(), m.gone)).collect::<Vec<_>>(), [("Left: Two", 1, "7", true), ("Unknown", 0, "", true)]);
        std::fs::remove_file(save.join("a.sav")).unwrap();
        let id = versions(&s, "Left: Two")[0].id.clone();
        assert_eq!(restore(&v[0], &s, &id).unwrap(), (1, 0, 0));
        assert_eq!(std::fs::read(save.join("a.sav")).unwrap(), b"one");
        // one whose folder the person chose: with the same folder again it goes back, with another one it cannot
        let id = versions(&s, "Unknown")[0].id.clone();
        let with = |p: &Path| with_custom(vec![], &[Custom { name: "Unknown".into(), paths: vec![p.display().to_string()] }]).remove(0);
        assert_eq!(restore(&with(&d), &s, &id).unwrap_err(), lost());
        assert_eq!(restore(&with(&save), &s, &id).unwrap().0, 1);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    #[ignore = "changes the Recycle Bin: only in the test VM"]
    fn vm_copies_go_to_the_recycle_bin() {
        dh_core::sys::only_in_vm();
        let d = temp("saves-bin");
        let s = Settings { backup_root: d.display().to_string(), ..Default::default() };
        let v = d.join(r"G\20260131-235959");
        std::fs::create_dir_all(&v).unwrap();
        std::fs::write(v.join("backup.json"), "{}").unwrap();
        recycle(&s, "G").unwrap();
        assert!(!d.join("G").exists() && recycle(&s, "G").is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Downloads the real list: `cargo test -p dh_games -- --ignored real_manifest --nocapture`.
    #[test]
    #[ignore]
    fn real_manifest() {
        let t = std::time::Instant::now();
        let text = web::agent(Duration::from_secs(120)).get(MANIFEST).call().unwrap().body_mut().with_config().limit(64 << 20).read_to_string().unwrap();
        println!("{} MB in {:?}", text.len() >> 20, t.elapsed());
        let t = std::time::Instant::now();
        let i = index(&text).unwrap();
        println!("{} games in {:?}", i.len(), t.elapsed());
        assert!(i.len() > 10_000 && i.iter().any(|e| e.steam == Some(367520)));
        for m in matches(&i, discover::known()) {
            let r = row(m, &Settings { backup_root: r"C:\none".into(), ..Default::default() });
            println!("{}: {} files, {} bytes", r.m.entry.name, r.files, r.bytes);
        }
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_real_folder_registry_and_exit() {
        dh_core::sys::only_in_vm();
        let exe = crate::testing::test_game("Terraria");
        let d = known_folder(Known::Documents).join(r"My Games\Terraria\Players");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("hero.plr"), b"level 1").unwrap();
        let mut s = Settings { backup_root: r"C:\dh\saves".into(), auto_on_exit: true, imported: true, ..Default::default() };
        let _ = std::fs::remove_dir_all(&s.backup_root);
        settings::save("saves", &s).unwrap();
        let g = crate::library::Game::from_exe("Terraria", &exe);
        let id = crate::library::change(|l| l.upsert(g)).unwrap();
        let r = after_game("Terraria", &exe).map_err(|e| format!("{e:?}")).unwrap();
        assert!(matches!(r, Some(Done::New { .. })), "automatic backup at exit");
        assert!(matches!(after_game("Terraria", &exe).unwrap(), Some(Done::Same)));
        s = load();
        let rows = Mutex::new(vec![]);
        let known = scan(&s, false, &|_| {}, |r| { rows.lock().unwrap().push(r); true }).unwrap();
        let rows = rows.into_inner().unwrap();
        let row = rows.iter().find(|r| r.m.entry.name == "Terraria").unwrap();
        println!("known={known} files={} versions={:?}", row.files, row.versions.iter().map(|v| (&v.id, &v.info.label)).collect::<Vec<_>>());
        std::fs::write(d.join("hero.plr"), b"corrupt").unwrap();
        let old = versions(&s, "Terraria")[0].id.clone();
        println!("restored {:?}", restore(&row.m, &s, &old).map_err(|e| format!("{e:?}")).unwrap());
        assert_eq!(std::fs::read(d.join("hero.plr")).unwrap(), b"level 1");
        let v = versions(&s, "Terraria");
        assert!(v.len() == 2 && v.iter().any(|v| v.info.label == SAFETY));
        // a changed backup is refused and nothing is written
        let f = game_dir(&s, "Terraria").join(&old).join("files");
        let one = expand(&format!(r"{}\*\Players\hero.plr", f.display())).0;
        println!("{one:?}");
        for o in &one {
            std::fs::write(o, b"tampered").unwrap();
            println!("{:?}", restore(&row.m, &s, &old).unwrap_err());
        }
        assert_eq!(std::fs::read(d.join("hero.plr")).unwrap(), b"level 1");
        crate::library::change(|l| { l.games.retain(|x| x.id != id); Ok(()) }).unwrap();
        settings::save("saves", &Settings::default()).unwrap();
    }
}
