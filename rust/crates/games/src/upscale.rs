//! The games of this PC, what each one has for upscaling and what is newer. Kept on the disk, so that the page opens with
//! everything on it; a quiet check keeps it true while DarkHub runs.
use crate::fsx::{self, Fail, Res, fail};
use crate::optiscaler::{self, Choice, Gpu, Installed};
use crate::{discover, dlss, library};
use dh_core::{nav, settings, sys, work};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DAY: i64 = 86_400_000;

// --------------------------------------------------------------------- files
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Dlss,
    FrameGen,
    Ray,
    Fsr,
    Xess,
}
impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Dlss, Kind::FrameGen, Kind::Ray, Kind::Fsr, Kind::Xess];
    pub fn name(self) -> &'static str {
        ["DLSS", "Frame Generation", "Ray Reconstruction", "FSR", "XeSS"][self as usize]
    }
    pub fn nvidia(self) -> bool {
        self <= Kind::Ray
    }
}
/// What a file is, from its lower-case name.
pub fn kind(n: &str) -> Option<Kind> {
    Some(match n {
        "nvngx_dlss.dll" => Kind::Dlss,
        "nvngx_dlssg.dll" => Kind::FrameGen,
        "nvngx_dlssd.dll" => Kind::Ray,
        "libxess.dll" | "libxess_dx11.dll" => Kind::Xess,
        _ if n.ends_with(".dll") && !n.contains("framegeneration") && !n.contains("frameinterpolation") && (n.contains("fsr2") || n.contains("fsr3") || n.starts_with("amd_fidelityfx_")) => Kind::Fsr,
        _ => return None,
    })
}
pub fn name_of(f: &Path) -> String {
    f.file_name().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// An upscaler file of a game.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Part {
    pub kind: Kind,
    pub file: PathBuf,
    pub version: Option<String>,
    /// Version of the file that the game brought, while DarkHub keeps it beside this one. Empty: it does not say.
    pub kept: Option<String>,
    pub x64: bool,
}
impl Part {
    /// DLSS 1: later versions speak another language, and the game would lose DLSS.
    pub fn first(&self) -> bool {
        self.kind.nvidia() && self.version.as_deref().and_then(|v| v.split('.').next()?.parse::<u32>().ok()).is_some_and(|v| v < 2)
    }
}

/// Files of a folder tree by their lower-case name, the ones nearest to the top first. No folder is skipped but our own
/// copies: Unreal keeps DLSS under Engine\Plugins and others under Content.
pub fn find(root: &Path, wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let (mut v, mut todo, mut left) = (vec![], vec![(root.to_path_buf(), 0)], 200_000);
    while let Some((d, n)) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten().take(left) {
            left -= 1;
            let Ok(t) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_lowercase();
            if t.is_file() && wanted(&name) {
                v.push(e.path());
            } else if t.is_dir() && n < 9 && !["optiscaler_backups", "dlss5_backups"].contains(&name.as_str()) {
                todo.push((e.path(), n + 1)); // a link reports neither: it is not followed
            }
        }
    }
    v.sort_by_key(|f| (f.components().count(), f.clone()));
    v
}
/// Files of FSR before 4 do not carry its version, but their names do.
fn version(k: Kind, f: &Path) -> Option<String> {
    let n = name_of(f);
    match k {
        Kind::Fsr if n.contains("fsr2") => Some("2".into()),
        Kind::Fsr if n.contains("fsr3") => Some("3".into()),
        Kind::Fsr if n.contains("loader") => None,
        Kind::Fsr if !n.contains("upscaler") => Some("3.1".into()),
        _ => fsx::file_version(f),
    }
}
fn part(f: &Path) -> Option<Part> {
    let k = kind(&name_of(f))?;
    let kept = Some(dlss::kept(f)).filter(|o| k.nvidia() && o.is_file()).map(|o| fsx::file_version(&o).unwrap_or_default());
    Some(Part { kind: k, version: version(k, f), kept, x64: fsx::is_x64(f), file: f.into() })
}
/// Upscaler files of a game, wherever they are in its folder. The ones that are only OptiScaler's do not count.
pub fn parts(dir: &Path) -> Vec<Part> {
    let files = find(dir, |n| kind(n).is_some() || n.eq_ignore_ascii_case(optiscaler::RECORD));
    let at = files.iter().find(|f| kind(&name_of(f)).is_none()).and_then(|f| f.parent());
    own(&files, &optiscaler::past(at.unwrap_or(dir)))
}
fn own(files: &[PathBuf], past: &optiscaler::Past) -> Vec<Part> {
    files.iter().filter(|f| !past.placed(f) || past.originals.contains_key(&fsx::key(f))).filter_map(|f| part(f)).collect()
}

/// DarkHub's folder where only administrators write, when it is there: asking for it would make it.
pub fn admin_dir(name: &str) -> Option<PathBuf> {
    let there = PathBuf::from(std::env::var_os("ProgramData")?).join(format!("DarkHub-{name}")).is_dir();
    there.then(|| sys::admin_dir(name).ok()).flatten()
}

// --------------------------------------------------------------------- games
/// A game and what was found in its folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Look {
    pub name: String,
    pub store: String,
    pub app_id: String,
    pub cover: String,
    pub dir: PathBuf,
    pub exe: Option<PathBuf>,
    /// Folder that somebody chose for OptiScaler.
    pub chosen: Option<PathBuf>,
    /// In the library: its id there, and whether OptiScaler is looked after when the game opens.
    pub id: String,
    pub on_launch: bool,
    /// When the folder was read; 0: never, only the name is known.
    pub at: i64,
    /// Where OptiScaler is or would go.
    pub target: PathBuf,
    pub x64: bool,
    pub parts: Vec<Part>,
    pub anticheat: Option<String>,
    pub opti: Option<Installed>,
    /// OptiScaler that DarkHub did not put there.
    pub by_hand: bool,
    /// An install that stopped midway, or lost its files.
    pub broken: bool,
    /// Folder of an old DarkHub DLSS 5 install.
    pub old: Option<PathBuf>,
}
impl Look {
    pub fn key(&self) -> String {
        fsx::key(&self.dir)
    }
    /// The file that tells the version: the oldest of NVIDIA's (an update brings all of them), the newest of the others.
    pub fn part(&self, k: Kind) -> Option<&Part> {
        let v = |p: &Part| p.version.clone().unwrap_or_default();
        self.parts.iter().filter(|p| p.kind == k).reduce(|a, b| if fsx::older(&v(a), &v(b)) == k.nvidia() { a } else { b })
    }
    pub fn any(&self) -> bool {
        !self.parts.is_empty() || self.opti.is_some() || self.broken || self.old.is_some()
    }
    /// All that it has is of 32 bits or from the time of DLSS 1: nothing newer goes in.
    pub fn fixed(&self) -> bool {
        self.opti.is_none() && !self.parts.is_empty() && self.parts.iter().all(|p| !p.x64 || p.first())
    }
    /// What the covers and the library know a game by.
    pub fn game(&self) -> library::Game {
        let exe_path = self.exe.as_ref().map(|e| e.display().to_string()).unwrap_or_default();
        library::Game { name: self.name.clone(), store: self.store.clone(), exe_path, steam_app_id: self.app_id.clone(), cover_path: self.cover.clone(), ..Default::default() }
    }
}

/// Without the pictures that some names of games and windows have: no font of DarkHub draws them, and each would be an
/// empty box.
pub fn legible(name: &str) -> String {
    let words = name.replace(|c| matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{1f000}'..='\u{1faff}'), " ").split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() { name.into() } else { words }
}
/// The games of the stores, of the library and of the folders added by hand, without opening their folders. The program and
/// the folder for OptiScaler are the library's, then the store's.
pub fn places() -> Vec<Look> {
    let mut v: Vec<Look> = discover::known().into_iter().map(|f| {
        // of a program added by hand the folder may be one inside the game
        let dir = if f.store.is_empty() { optiscaler::root_of(f.exe.as_deref().and_then(|e| e.parent()).unwrap_or(&f.dir)) } else { f.dir };
        Look { name: f.name, store: f.store.into(), app_id: f.app_id, dir, exe: f.exe, ..Default::default() }
    }).collect();
    for d in settings::load::<Vec<PathBuf>>("dlss-folders") {
        if d.is_dir() && !v.iter().any(|l| fsx::key(&l.dir) == fsx::key(&d) || fsx::inside(&d, &l.dir)) {
            v.push(Look { name: d.file_name().unwrap_or_default().to_string_lossy().into(), dir: d, ..Default::default() });
        }
    }
    for g in library::all().games {
        let exe = Path::new(&g.exe_path);
        if let Some(l) = v.iter_mut().filter(|l| fsx::inside(exe, &l.dir)).max_by_key(|l| l.dir.as_os_str().len()) {
            (l.name, l.id, l.cover, l.on_launch) = (g.name.clone(), g.id.clone(), g.cover_path.clone(), g.optiscaler.apply_on_launch);
            l.exe = Some(exe.into()).filter(|e: &PathBuf| e.is_file()).or(l.exe.take());
            l.chosen = Some(PathBuf::from(g.optiscaler.target_dir.trim())).filter(|d| d.is_dir());
            if !g.steam_app_id.is_empty() {
                l.app_id = g.steam_app_id;
            }
        }
    }
    // a program that sits among others says nothing about what is around it
    v.retain(|l| l.dir.parent().is_some() && !["desktop", "downloads", "documents", "games", "jogos"].contains(&name_of(&l.dir).as_str()));
    let mut seen = BTreeSet::new();
    v.retain(|l| seen.insert(l.key()));
    v.iter_mut().for_each(|l| l.name = legible(&l.name));
    v
}

/// Reads one game: one walk over its folder, then only the files that matter.
pub fn look(l: &Look) -> Look {
    let at = fsx::now_ms();
    let marks = [optiscaler::RECORD.to_lowercase(), "optiscaler.ini".into(), dlss::OLD_RECORD.to_lowercase()];
    let files = find(&l.dir, |n| kind(n).is_some() || marks.iter().any(|m| m == n));
    let place = |m: &str| files.iter().find(|f| name_of(f) == m)?.parent().map(PathBuf::from);
    let [record, ini, old] = [&marks[0], &marks[1], &marks[2]].map(|m| place(m));
    let mut l = Look { at, old, parts: vec![], anticheat: None, opti: None, by_hand: false, broken: false, ..l.clone() };
    if files.is_empty() && l.chosen.is_none() {
        return l; // nothing to ask about it
    }
    l.exe = l.exe.filter(|e| e.is_file()).or_else(|| discover::main_exe(&l.dir));
    let beside = l.exe.as_ref().map(|e| optiscaler::real(e));
    l.x64 = beside.as_ref().is_some_and(|b| fsx::maybe_x64(&b.0));
    let there = record.is_some() || ini.is_some();
    l.target = record.or(l.chosen.clone()).or(ini).or(beside.map(|b| b.1)).unwrap_or(l.dir.clone());
    let past = optiscaler::past(&l.target);
    let loader = if there { optiscaler::loaders(&l.target).into_iter().find(|x| x.1) } else { None };
    l.broken = past.broken() || past.record.is_some() && loader.is_none();
    l.by_hand = past.record.is_none() && !l.broken && loader.is_some();
    l.parts = own(&files, &past);
    l.opti = match (past.record, loader) {
        (Some(r), _) => Some(r.optiscaler),
        (None, Some(x)) if l.by_hand => Some(Installed { source_version: fsx::file_version(&l.target.join(&x.0)), loader: x.0, ..Default::default() }),
        _ => None,
    };
    l.anticheat = fsx::anticheat_near(&l.target);
    l
}

// --------------------------------------------------------------------- store
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Seen {
    pub tag: String,
    pub page: String,
    /// When it was published by the last answer.
    pub at: i64,
}
/// The newest versions, as far as the last answers go.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Known {
    pub dlss: Seen,
    pub opti: Seen,
    pub autopilot: Seen,
    /// Last question, answered or not.
    pub tried: i64,
    /// A release of OptiScaler that DarkHub does not know how to use.
    pub beyond: String,
    /// Version inside NVIDIA's files, by name: a release has one number, and a file in it can have a lower one.
    pub real: BTreeMap<String, String>,
}
impl Known {
    /// Newest version of one of NVIDIA's files.
    pub fn nvidia(&self, file: &str) -> Option<&str> {
        self.real.get(file).map(String::as_str).or(self.dlss.tag.strip_prefix('v'))
    }
    pub fn behind(&self, p: &Part) -> bool {
        let new = self.nvidia(&name_of(&p.file));
        p.kind.nvidia() && p.x64 && !p.first() && p.version.as_deref().zip(new).is_some_and(|(v, new)| fsx::older(v, new))
    }
    /// Time to ask again: a day after the last answer, half an hour after a silence. A clock that was set back does not
    /// stop it.
    pub fn due(&self, now: i64) -> bool {
        let good = self.dlss.at.min(self.opti.at);
        good > now || self.tried > now || now - good > DAY && now - self.tried > DAY / 48
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Step {
    Opti,
    Dlss,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Only its name is known.
    Unread,
    Open,
    AntiCheat,
    Broken,
    Update,
    Fine,
    Nothing,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Store {
    pub games: Vec<Look>,
    /// When all of them were read.
    pub at: i64,
    /// Name of the graphics card.
    pub card: String,
    pub known: Known,
    /// OptiScaler on this PC: the newest and the one before it.
    pub packs: [Option<String>; 2],
    /// Installed DLSS 5 Autopilot.
    pub autopilot: Option<String>,
    /// What the person wants to keep as it is, by game.
    pub held: BTreeMap<String, BTreeSet<Step>>,
    /// Games with something to update.
    #[serde(skip)]
    pub waiting: BTreeSet<String>,
}
impl Store {
    pub fn gpu(&self) -> Gpu {
        optiscaler::gpu(&self.card)
    }
    pub fn find(&self, key: &str) -> Option<&Look> {
        self.games.iter().find(|l| l.key() == key)
    }
    /// By its folder, a program in it or its name.
    pub fn named(&self, what: &str) -> Option<&Look> {
        let (key, name) = (fsx::key(what), legible(what).to_lowercase());
        self.games.iter().find(|l| l.key() == key || fsx::inside(Path::new(what), &l.dir)).or_else(|| self.games.iter().find(|l| l.name.to_lowercase() == name))
    }
    /// The OptiScaler that an install uses.
    pub fn opti(&self) -> Option<&str> {
        let new = self.known.opti.tag.as_str();
        if new.is_empty() || new == self.known.beyond { self.packs[0].as_deref() } else { Some(new) }
    }
    /// What is newer for a game, wanted or not.
    pub fn newer(&self, l: &Look) -> Vec<Step> {
        let plain = |v: &str| v.trim_start_matches('v').to_string();
        let opti = !l.by_hand && !l.broken && l.opti.as_ref().zip(self.opti()).is_some_and(|(i, new)| i.source_version.as_deref().is_none_or(|v| fsx::older(&plain(v), &plain(new))));
        let nvidia = self.gpu() == Gpu::Nvidia && l.parts.iter().any(|p| self.known.behind(p));
        [(opti, Step::Opti), (nvidia, Step::Dlss)].into_iter().filter(|s| s.0).map(|s| s.1).collect()
    }
    /// What there is of newer versions for a game is known: before the first answer nothing is up to date.
    pub fn compared(&self, l: &Look) -> bool {
        let nvidia = self.gpu() == Gpu::Nvidia && l.parts.iter().any(|p| p.kind.nvidia() && p.x64 && !p.first());
        !(nvidia && self.known.dlss.tag.is_empty() || l.opti.is_some() && !l.by_hand && self.opti().is_none())
    }
    pub fn held(&self, l: &Look, s: Step) -> bool {
        self.held.get(&l.key()).is_some_and(|h| h.contains(&s))
    }
    pub fn steps(&self, l: &Look) -> Vec<Step> {
        self.newer(l).into_iter().filter(|s| !self.held(l, *s)).collect()
    }
    /// What the button of one game does: what is wanted, or else what was left as it is.
    pub fn todo(&self, l: &Look) -> Vec<Step> {
        Some(self.steps(l)).filter(|s| !s.is_empty()).unwrap_or_else(|| self.newer(l))
    }
    /// The first that applies.
    pub fn state(&self, l: &Look, open: bool) -> State {
        match () {
            () if l.at == 0 => State::Unread,
            () if !l.any() => State::Nothing,
            () if open => State::Open,
            () if l.anticheat.is_some() => State::AntiCheat,
            () if l.broken => State::Broken,
            () if !self.steps(l).is_empty() => State::Update,
            () => State::Fine,
        }
    }
    fn put(&mut self, l: Look) {
        // a slow reading must not bring back what a job has changed since
        if let Some(x) = self.games.iter_mut().find(|x| x.key() == l.key() && x.at <= l.at) {
            *x = l;
        }
    }
    /// The games that are there now, with what is already known about each.
    fn merge(&mut self, places: Vec<Look>) {
        let old = std::mem::take(&mut self.games);
        self.games = places.into_iter().map(|p| match old.iter().find(|l| l.key() == p.key()) {
            Some(l) => Look { name: p.name, store: p.store, app_id: p.app_id, cover: p.cover, dir: p.dir, exe: p.exe.or(l.exe.clone()), chosen: p.chosen.or(l.chosen.clone().filter(|_| p.id.is_empty())), id: p.id, on_launch: p.on_launch, ..l.clone() },
            None => p,
        }).collect();
    }
}

static STORE: Mutex<Option<Arc<Store>>> = Mutex::new(None);
/// The lock is only held to take or replace the pointer, never while something works.
fn cell() -> std::sync::MutexGuard<'static, Option<Arc<Store>>> {
    STORE.lock().unwrap_or_else(|e| e.into_inner())
}
/// What is known now; None until the first `load`. For `show`: it never waits.
pub fn now() -> Option<Arc<Store>> {
    cell().clone()
}
/// The same, from the disk the first time: not on the window's thread.
pub fn load() -> Arc<Store> {
    if let Some(s) = now() {
        return s;
    }
    let mut s: Store = if cfg!(test) { Store::default() } else { settings::load("upscaling") };
    tell(&mut s);
    cell().get_or_insert(Arc::new(s)).clone()
}
pub fn change(f: impl FnOnce(&mut Store)) {
    edit(true, f);
}
/// `save`: false while many changes follow each other, when the last one writes them all.
fn edit(save: bool, f: impl FnOnce(&mut Store)) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Store::clone(&load());
    f(&mut s);
    tell(&mut s);
    if save && !cfg!(test) {
        settings::save_later("upscaling", &s);
    }
    *cell() = Some(Arc::new(s));
}
/// Counts what there is to update and puts it on the home page, where it stays closed when the person closed it.
fn tell(s: &mut Store) {
    let list: Vec<&Look> = s.games.iter().filter(|l| s.state(l, false) == State::Update).collect();
    let now: BTreeSet<String> = list.iter().map(|l| l.key()).collect();
    if now == s.waiting {
        return;
    }
    let all: BTreeSet<Step> = list.iter().flat_map(|l| s.steps(l)).collect();
    let one = |a: &str, b: &str, both: &str| if all.len() > 1 { both.to_string() } else if all.contains(&Step::Dlss) { a.into() } else { b.into() };
    let (pt, en) = (one("DLSS mais novo", "OptiScaler mais novo", "DLSS e OptiScaler mais novos"), one("a newer DLSS", "a newer OptiScaler", "a newer DLSS and OptiScaler"));
    match &list[..] {
        [] => nav::unnote("upscale"),
        [l] => nav::note(nav::Note { id: "upscale", icon: "Expand", text: [format!("{}: há {pt}", l.name), format!("{}: there is {en}", l.name)], page: "optiscaler", tab: format!("game:{}", l.dir.display()), bad: false }),
        l => nav::note(nav::Note { id: "upscale", icon: "Expand", text: [format!("{} jogos com {pt} para instalar", l.len()), format!("{} games have {en} to install", l.len())], page: "optiscaler", tab: String::new(), bad: false }),
    }
    s.waiting = now;
}

/// The card with the most memory of its own: the sensors start later than the first check.
fn card() -> String {
    use windows::Win32::Graphics::Dxgi::*;
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return String::new() };
        let real = |d: &DXGI_ADAPTER_DESC1| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0;
        (0..).map_while(|i| f.EnumAdapters1(i).ok()).filter_map(|a| a.GetDesc1().ok()).filter(real).max_by_key(|d| d.DedicatedVideoMemory).map(|d| fsx::wide(&d.Description)).unwrap_or_default()
    }
}

// ------------------------------------------------------------------- reading
static READING: AtomicBool = AtomicBool::new(false);
pub fn reading() -> bool {
    READING.load(Relaxed)
}
/// `f` with the disk and the processor last in line for this thread. Only for reading: whoever waited for a lock taken in
/// here would wait long.
fn behind<T>(f: impl FnOnce() -> T) -> T {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END};
    struct End;
    impl Drop for End {
        fn drop(&mut self) {
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END) };
        }
    }
    let _end = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }.is_ok().then_some(End);
    f()
}
/// Reads every game again, the ones never read first. Each one is on the list as soon as it was read; `told` is called after each.
pub fn scan(told: &(dyn Fn() + Sync)) {
    if READING.swap(true, Relaxed) {
        return; // somebody is already at it
    }
    struct End;
    impl Drop for End {
        fn drop(&mut self) {
            READING.store(false, Relaxed);
        }
    }
    let end = End;
    let (all, card, packs, autopilot) = (places(), card(), optiscaler::packs(), dlss::autopilot().map(|a| a.0));
    edit(false, |s| {
        s.merge(all);
        (s.card, s.packs, s.autopilot) = (card, packs, autopilot);
    });
    told();
    let mut games = load().games.clone();
    games.sort_by_key(|l| l.at != 0);
    work::each(games, 2, |l| {
        let l = behind(|| look(&l));
        edit(false, |s| s.put(l));
        told();
        true
    });
    change(|s| s.at = fsx::now_ms());
    drop(end);
    told();
}
/// One game again, after its files changed.
pub fn again(key: &str) {
    if let Some(l) = load().find(key).map(look) {
        change(|s| s.put(l));
    }
}
/// Changes what is known about one game.
fn about(key: &str, f: impl FnOnce(&mut Look)) {
    change(|s| _ = s.games.iter_mut().find(|l| l.key() == key).map(f));
}
/// The person said which program a game is, or the folder for OptiScaler.
pub fn point(key: &str, exe: Option<PathBuf>, chosen: Option<PathBuf>) {
    let s = load();
    let Some(l) = s.find(key) else { return };
    if let Some(d) = &chosen {
        in_library(l, |o| o.target_dir = d.display().to_string());
    }
    about(key, |l| {
        l.exe = exe.or(l.exe.take());
        l.chosen = chosen.or(l.chosen.take());
    });
    again(key);
}
/// What was found out about a game that has nothing, and so was not looked at closely.
pub fn learn(key: &str, exe: PathBuf, target: PathBuf) {
    about(key, |l| (l.x64, l.exe, l.target) = (fsx::maybe_x64(&optiscaler::real(&exe).0), Some(exe), target));
}
/// Leaves these as they are, until the person updates the game by hand, which is `on: false`.
pub fn hold(key: &str, x: &[Step], on: bool) {
    let s = load();
    if x.iter().all(|x| s.held.get(key).is_some_and(|h| h.contains(x)) == on) {
        return;
    }
    change(|s| {
        let h = s.held.entry(key.into()).or_default();
        x.iter().for_each(|x| _ = if on { h.insert(*x) } else { h.remove(x) });
        s.held.retain(|_, h| !h.is_empty());
    });
}
/// Whether the library looks after OptiScaler when it opens the game. Writes: not on the window's thread.
pub fn on_launch(l: &Look, on: bool) {
    about(&l.key(), |l| l.on_launch = on);
    in_library(l, |o| look_after(o, l, on));
}
fn look_after(o: &mut library::Opti, l: &Look, on: bool) {
    o.apply_on_launch = on;
    // one installed before the game was in the library: without what it has now there would be nothing to put back
    if let Some(i) = l.opti.as_ref().filter(|_| on && !l.by_hand) {
        Choice::from(i).store(o);
        (o.enabled, o.target_dir) = (true, l.target.display().to_string());
    }
}
/// The Autopilot was installed or removed.
pub fn autopilot_now() {
    let a = dlss::autopilot().map(|a| a.0);
    change(|s| s.autopilot = a);
}
/// Asks for the newest versions. What does not answer stays as it was, and the last failure comes along.
pub fn check(k: &Known, autopilot: bool) -> (Known, Option<Fail>) {
    let (mut k, mut bad, at) = (k.clone(), None, fsx::now_ms());
    k.tried = at;
    match dlss::latest() {
        Ok((tag, _)) => {
            if tag != k.dlss.tag {
                k.real.clear();
            }
            k.dlss = Seen { page: format!("https://github.com/NVIDIA/DLSS/releases/tag/{tag}"), tag, at };
        }
        Err(e) => bad = Some(e),
    }
    // one that was too new is looked at again: DarkHub may have learned it since
    match optiscaler::latest().and_then(|a| Ok((if a.tag == k.opti.tag && a.tag != k.beyond { None } else { optiscaler::knows(&a.tag)? }, a))) {
        Ok((knows, a)) => {
            match knows {
                Some(false) => k.beyond = a.tag.clone(),
                Some(true) => k.beyond.clear(),
                None => {}
            }
            k.opti = Seen { tag: a.tag, page: a.page, at };
        }
        Err(e) => bad = Some(e),
    }
    if autopilot {
        match dlss::autopilot_latest() {
            Ok(a) => k.autopilot = Seen { tag: a.tag, page: a.page, at },
            Err(e) => bad = Some(e),
        }
    }
    (k, bad)
}
/// The newest versions, into the list. For cards that run DLSS 5 also its Autopilot.
pub fn check_now() -> Option<Fail> {
    let s = load();
    let (k, bad) = check(&s.known, s.autopilot.is_some() || dlss::tier(&s.card) > 0);
    change(|s| {
        // an update that went on meanwhile knows more about the files of this release
        let real = if s.known.dlss.tag == k.dlss.tag { std::mem::take(&mut s.known.real) } else { k.real.clone() };
        s.known = Known { real, ..k };
    });
    bad
}
/// Keeps the list true: some seconds after DarkHub opened, then once a day. Not while somebody plays; but a program that is
/// always open inside the folder of a game puts it off for three days at most.
pub fn watch(ctx: egui::Context) {
    std::thread::spawn(move || {
        work::quiet();
        let told = || ctx.request_repaint_of(egui::ViewportId::ROOT);
        load();
        told();
        std::thread::sleep(Duration::from_secs(20));
        loop {
            let (s, now) = (load(), fsx::now_ms());
            if s.known.due(now) && !sys::in_use().full_screen && (now - s.at > 3 * DAY || open(&s.games).is_empty()) {
                scan(&told);
                check_now();
                told();
            }
            std::thread::sleep(Duration::from_secs(600));
        }
    });
}
/// The games that are running, by key.
pub fn open(games: &[Look]) -> BTreeSet<String> {
    let all: Vec<String> = fsx::processes().iter().filter_map(|p| fsx::process_path(p.0)).map(fsx::key).collect();
    games.iter().map(Look::key).filter(|k| all.iter().any(|p| p.strip_prefix(k.as_str()).is_some_and(|r| r.starts_with('\\')))).collect()
}

// -------------------------------------------------------------------- advice
/// Some upscaler would suit the game, but which one depends on its program, and that was not found.
pub const LOST: [&str; 2] = ["Escolha o programa do jogo para saber o que serve nele.", "Choose the game's program to know what suits it."];
/// The upscaler worth installing in a game with this card, and why. None: it is fine as it is, or cannot be better.
pub fn offer(card: Gpu, l: &Look) -> (Option<&'static str>, [&'static str; 2]) {
    let has = |k: Kind| l.parts.iter().any(|p| p.kind == k && p.x64 && !p.first());
    let new_fsr = l.part(Kind::Fsr).and_then(|p| p.version.clone()).is_some_and(|v| !fsx::older(&v, "4"));
    let [dlss, fsr, xess] = [Kind::Dlss, Kind::Fsr, Kind::Xess].map(has);
    if l.by_hand {
        return (None, ["Tem um OptiScaler que não foi o DarkHub que instalou. Os arquivos dele ficam como estão.", "It has an OptiScaler that DarkHub did not install. Its files stay as they are."]);
    }
    if l.opti.is_some() {
        return (None, ["O OptiScaler está instalado. No jogo, a tecla Insert abre o menu dele.", "OptiScaler is installed. In the game, the Insert key opens its menu."]);
    }
    if l.exe.is_some() && !l.x64 {
        return (None, ["Jogo de 32 bits: nenhum upscaler novo funciona nele.", "A 32-bit game: no newer upscaler works in it."]);
    }
    if !(dlss || fsr || xess) {
        return (None, if l.parts.is_empty() {
            ["Nenhum arquivo de DLSS, FSR ou XeSS nesta pasta.", "No DLSS, FSR or XeSS file in this folder."]
        } else {
            ["O DLSS 1 deste jogo não aceita versões mais novas.", "The DLSS 1 of this game does not take newer versions."]
        });
    }
    let r = match card {
        Gpu::Nvidia if dlss => (None, ["Já usa DLSS, o melhor para a sua placa.", "It already uses DLSS, the best for your card."]),
        Gpu::Nvidia => (Some("dlss"), ["O jogo não tem DLSS. O OptiScaler o coloca no lugar do que ele já tem, com imagem mais nítida.", "The game has no DLSS. OptiScaler puts it in the place of what it has, with a sharper picture."]),
        Gpu::Rdna(4) if new_fsr => (None, ["Já usa FSR 4, o melhor para a sua placa.", "It already uses FSR 4, the best for your card."]),
        Gpu::Rdna(_) => (Some("fsr4"), ["O OptiScaler troca o upscaler do jogo pelo FSR 4, com imagem mais nítida na sua placa.", "OptiScaler replaces the upscaler of the game with FSR 4, with a sharper picture on your card."]),
        Gpu::Intel if xess => (None, ["Já usa XeSS, o melhor para a sua placa.", "It already uses XeSS, the best for your card."]),
        Gpu::Intel => (Some("xess"), ["O OptiScaler troca o upscaler do jogo pelo XeSS, feito para a sua placa.", "OptiScaler replaces the upscaler of the game with XeSS, made for your card."]),
        _ if fsr || xess => (None, ["O jogo já tem um upscaler que funciona na sua placa.", "The game already has an upscaler that works on your card."]),
        _ => (Some("fsr31"), ["O jogo só tem DLSS, que a sua placa não roda. O OptiScaler coloca FSR no lugar.", "The game only has DLSS, which your card does not run. OptiScaler puts FSR in its place."]),
    };
    if r.0.is_some() && l.exe.is_none() {
        return (None, LOST);
    }
    r
}

// --------------------------------------------------------------------- doing
/// A file that an install needs: OptiScaler (one version, or the newest one) or one of NVIDIA's by its name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Want {
    Opti(Option<String>),
    Dlss(String),
}
impl Want {
    pub fn name(&self) -> &'static str {
        match self {
            Want::Opti(_) => "OptiScaler",
            Want::Dlss(f) => match kind(f) {
                Some(Kind::FrameGen) => "DLSS Frame Generation",
                Some(Kind::Ray) => "DLSS Ray Reconstruction",
                _ => "DLSS",
            },
        }
    }
}
pub type Get<'a> = &'a dyn Fn(&Want) -> Res<PathBuf>;

/// Brings what is wanted, from this PC or from its author. `say`: bytes so far and in all (0: not known).
pub fn supply(w: &Want, stop: &AtomicBool, say: &dyn Fn(u64, u64)) -> Res<PathBuf> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let s = load();
    match w {
        Want::Opti(Some(v)) => optiscaler::pack(Some(v)).ok_or_else(|| fail("Esta versão do OptiScaler não está mais neste PC:", "This version of OptiScaler is no longer on this PC:").with(v)),
        Want::Opti(None) => {
            if let Some(d) = s.opti().and_then(|v| optiscaler::pack(Some(v))) {
                return Ok(d);
            }
            let r = optiscaler::download(stop, say);
            let packs = optiscaler::packs();
            change(|s| {
                // published after the last question
                if r.is_ok() && packs[0].is_some() && s.opti() != packs[0].as_deref() {
                    s.known.opti.tag = packs[0].clone().unwrap_or_default();
                }
                s.packs = packs;
            });
            r
        }
        Want::Dlss(name) => {
            let tag = if s.known.dlss.tag.is_empty() { dlss::latest()?.0 } else { s.known.dlss.tag.clone() };
            let f = dlss::official(&tag, name, stop, say)?;
            if let Some(v) = fsx::file_version(&f).filter(|v| s.known.real.get(name) != Some(v)) {
                change(|s| _ = s.known.real.insert(name.clone(), v));
            }
            Ok(f)
        }
    }
}

pub enum Event {
    /// What is being downloaded, bytes so far and in all (0: not known).
    Get(&'static str, u64, u64),
    /// Key of the game whose files change now.
    Game(String),
    /// How it went with one, and whether files of it changed: also of one that failed later.
    Did(String, Result<(), Fail>, bool),
}
#[derive(Debug, Default)]
pub struct Report {
    /// Games that changed. One that turned out to have the newest files already is neither here nor below.
    pub done: usize,
    /// Games that did not get everything, and why.
    pub left: Vec<(String, Fail)>,
    /// How many of these changed in part.
    pub part: usize,
    pub stopped: bool,
}

/// Does the steps of each game. The downloads come first: a game that needs one that failed is not touched, and when they
/// are stopped no game is. Games that are open stay out, and with anti-cheat too unless `force`.
pub fn run(list: &[(String, Vec<Step>)], force: bool, stop: &AtomicBool, get: Get, say: &dyn Fn(Event)) -> Report {
    let (s, mut r, mut todo) = (load(), Report::default(), vec![]);
    let _busy = dh_core::proc::Busy::new("a troca de arquivos de jogos", "replacing game files");
    for (l, steps) in list.iter().filter_map(|(k, steps)| Some((s.find(k)?, steps))) {
        let no = match (&l.anticheat, fsx::running_in(&l.dir)) {
            (_, Some(_)) => fail("está aberto. Feche o jogo e tente de novo.", "is open. Close the game and try again."),
            (Some(a), _) if !force => fail("tem anti-cheat, que pode tratar arquivos trocados como trapaça:", "has an anti-cheat, which may treat replaced files as cheating:").with(a),
            _ => {
                todo.push((l, steps));
                continue;
            }
        };
        say(Event::Did(l.key(), Err(no.clone()), false));
        r.left.push((l.name.clone(), no));
    }
    let wants = |l: &Look, steps: &[Step]| {
        let mut v = BTreeSet::new();
        for x in steps {
            match x {
                Step::Opti => _ = v.insert(Want::Opti(None)),
                Step::Dlss => v.extend(l.parts.iter().filter(|p| s.known.behind(p)).map(|p| Want::Dlss(name_of(&p.file)))),
            }
        }
        v
    };
    let mut missing = BTreeMap::new();
    for w in todo.iter().flat_map(|(l, steps)| wants(l, steps)).collect::<BTreeSet<_>>() {
        match get(&w) {
            Ok(f) => {
                // a file that is not as new as its release: no game is behind it for ever
                if let (Want::Dlss(n), Some(v)) = (&w, fsx::file_version(&f)) {
                    change(|s| _ = s.known.real.insert(n.clone(), v));
                }
            }
            Err(e) => _ = missing.insert(w, e),
        }
        if stop.load(Relaxed) {
            break;
        }
    }
    if stop.load(Relaxed) {
        return Report { stopped: true, ..r };
    }
    let known = load().known.clone();
    for (l, steps) in todo {
        if stop.load(Relaxed) {
            r.stopped = true;
            break;
        }
        let (key, mut changed) = (l.key(), false);
        let done = if let Some(e) = wants(l, steps).iter().find_map(|w| missing.get(w)) {
            Err(e.clone())
        } else {
            say(Event::Game(key.clone()));
            let was = look(l); // the list may be days old, and the game may have updated itself since
            let done = steps.iter().try_for_each(|x| {
                changed |= match x {
                    Step::Opti => put(l, &Choice::from(&l.opti.clone().unwrap_or_default()), None, force, get).map(|_| true)?,
                    Step::Dlss => dlss::update(&l.dir, force, &known, get)? > 0,
                };
                Ok(())
            });
            again(&key);
            // the step that failed may have replaced one of its files before
            changed |= done.is_err() && load().find(&key).is_some_and(|now| (&now.parts, &now.opti) != (&was.parts, &was.opti));
            done
        };
        match &done {
            Ok(()) => r.done += usize::from(changed),
            Err(e) => {
                r.part += usize::from(changed);
                r.left.push((l.name.clone(), e.clone()));
            }
        }
        say(Event::Did(key, done, changed));
    }
    r
}

/// OptiScaler in a game with these choices. `version`: one that is on this PC; None: the newest.
fn put(l: &Look, c: &Choice, version: Option<&str>, force: bool, get: Get) -> Res<optiscaler::Analysis> {
    let exe = l.exe.as_deref().ok_or_else(|| fail("Falta dizer qual é o programa do jogo.", "The program of the game is missing."))?;
    optiscaler::put(exe, Some(&l.target), c, load().gpu(), force, version, get)
}
pub fn install(key: &str, c: &Choice, version: Option<&str>, force: bool, get: Get) -> Res<()> {
    let s = load();
    let l = s.find(key).ok_or_else(gone)?;
    let _busy = dh_core::proc::Busy::new("a troca de arquivos de jogos", "replacing game files");
    let r = put(l, c, version, force, get);
    again(key);
    r?;
    in_library(l, |o| {
        c.clone().store(o);
        (o.enabled, o.target_dir) = (true, l.target.display().to_string());
    });
    Ok(())
}
/// Back to the game's own files. `manual`: with a copy made by hand on top. Answers with the ones that are lost.
pub fn take_out(key: &str, manual: Option<&str>) -> Res<Vec<String>> {
    let s = load();
    let l = s.find(key).ok_or_else(gone)?;
    let _busy = dh_core::proc::Busy::new("a troca de arquivos de jogos", "replacing game files");
    let r = optiscaler::restore(&l.target, manual);
    again(key);
    let lost = r?;
    in_library(l, |o| o.enabled = false);
    Ok(lost)
}
pub fn gone() -> Fail {
    fail("Este jogo não está mais no PC.", "This game is no longer on the PC.")
}
/// The library opens the game with the same choices. Games that are not in it stay out.
pub fn in_library(l: &Look, f: impl FnOnce(&mut library::Opti)) {
    if !l.id.is_empty() {
        // it only opens the game as before when this cannot be written
        let _ = library::change(|lib| {
            lib.games.iter_mut().find(|g| g.id == l.id).map(|g| f(&mut g.optiscaler));
            Ok(())
        });
    }
}

/// Tests that use the store: one at a time, each from its own start.
#[cfg(test)]
pub fn alone(s: Store) -> std::sync::MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    *cell() = None;
    change(|x| *x = s);
    one
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fsx::temp;
    use dlss::fake;

    /// A 64-bit program that nobody starts.
    pub fn program(f: &Path) {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::copy(r"C:\Windows\System32\where.exe", f).unwrap();
    }
    fn write(f: PathBuf, b: impl AsRef<[u8]>) {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, b).unwrap();
    }
    pub fn seen(tag: &str) -> Seen {
        Seen { tag: tag.into(), page: "https://github.com/x".into(), at: fsx::now_ms() }
    }
    fn known(dlss: &str, opti: &str) -> Known {
        Known { dlss: seen(dlss), opti: seen(opti), tried: fsx::now_ms(), ..Default::default() }
    }
    fn part(k: Kind, file: &str, v: &str) -> Part {
        Part { kind: k, file: file.into(), version: Some(v.into()), kept: None, x64: true }
    }
    /// A release of OptiScaler with the files that make trouble: they have the names of a game's.
    fn package(d: &Path, tag: &str) {
        write(d.join("OptiScaler.dll"), format!("xx OptiScaler {tag}"));
        write(d.join("OptiScaler.ini"), "[Upscalers]\r\nDx12Upscaler=auto\r\n");
        write(d.join("libxess.dll"), fake([2, 0, 1, 0]));
        write(d.join("amd_fidelityfx_upscaler_dx12.dll"), fake([4, 0, 2, 0]));
        write(d.join("version.txt"), tag);
    }
    fn tree(d: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        find(d, |_| true).into_iter().map(|f| (f.clone(), std::fs::read(f).unwrap())).collect()
    }

    #[test]
    fn a_game_is_read_wherever_its_files_are() {
        let d = temp("look");
        // Unreal: a small program on top, the real one below, DLSS among the plugins
        let g = d.join("Unreal");
        program(&g.join("Game.exe"));
        program(&g.join(r"Game\Binaries\Win64\Game-Win64-Shipping.exe"));
        write(g.join(r"Engine\Plugins\DLSS\Content\nvngx_dlss.dll"), fake([310, 2, 1, 0]));
        write(g.join(r"Engine\Plugins\XeSS\libxess.dll"), fake([1, 3, 1, 32]));
        let l = look(&Look { name: "U".into(), dir: g.clone(), ..Default::default() });
        assert_eq!((l.target.clone(), l.x64, l.any()), (g.join(r"Game\Binaries\Win64"), true, true));
        assert_eq!(l.parts.iter().map(|p| (p.kind, p.version.as_deref().unwrap())).collect::<Vec<_>>(), [(Kind::Xess, "1.3.1.32"), (Kind::Dlss, "310.2.1.0")]);
        // no upscaler: only one walk, and nothing to say about it
        program(&d.join(r"Small\small.exe"));
        let small = look(&Look { dir: d.join("Small"), ..Default::default() });
        assert!(!small.any() && small.at > 0 && small.exe.is_none());
        // what OptiScaler brings is not the game's, and its own INI is found
        let pack = d.join("pack");
        package(&pack, "v1");
        let _one = alone(Store { games: vec![l.clone()], card: "NVIDIA GeForce RTX 5060".into(), known: known("v310.2.1", "v1"), ..Default::default() });
        install(&l.key(), &Choice::default(), None, false, &|_| Ok(pack.clone())).unwrap();
        let after = load().find(&l.key()).unwrap().clone();
        assert_eq!((after.parts.len(), after.opti.as_ref().unwrap().input_api.as_str(), after.broken, after.by_hand), (2, "dlss", false, false));
        // a second time it still knows that the game speaks DLSS
        install(&l.key(), &Choice::from(after.opti.as_ref().unwrap()), None, false, &|_| Ok(pack.clone())).unwrap();
        assert_eq!(load().find(&l.key()).unwrap().opti.as_ref().unwrap().input_api, "dlss");
        // without its record it is somebody else's
        std::fs::remove_file(l.target.join(optiscaler::RECORD)).unwrap();
        std::fs::remove_dir_all(l.target.join("OptiScaler_Backups")).unwrap();
        assert!(look(&l).by_hand);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn versions_of_fsr_come_from_the_names_before_4() {
        for (n, k) in [("ffx_fsr2_api_x64.dll", "2"), ("ffx_fsr3upscaler_x64.dll", "3"), ("amd_fidelityfx_dx12.dll", "3.1")] {
            assert_eq!((kind(n), version(Kind::Fsr, Path::new(n)).as_deref()), (Some(Kind::Fsr), Some(k)));
        }
        assert!(kind("amd_fidelityfx_framegeneration_dx12.dll").is_none() && kind("libxess_fg.dll").is_none() && version(Kind::Fsr, Path::new("amd_fidelityfx_loader_dx12.dll")).is_none());
        let l = Look { parts: vec![part(Kind::Dlss, "a/nvngx_dlss.dll", "310.9.1.0"), part(Kind::Dlss, "b/nvngx_dlss.dll", "3.7.0.0"), part(Kind::Fsr, "x", "2"), part(Kind::Fsr, "y", "4.1.1")], ..Default::default() };
        assert_eq!((l.part(Kind::Dlss).unwrap().version.as_deref(), l.part(Kind::Fsr).unwrap().version.as_deref()), (Some("3.7.0.0"), Some("4.1.1")));
    }

    #[test]
    fn what_to_do_with_each_game() {
        let mut s = Store { card: "NVIDIA GeForce RTX 5060".into(), known: known("v310.9.16", "v0.9.5"), ..Default::default() };
        let mut l = Look { name: "G".into(), dir: r"C:\G".into(), at: 1, x64: true, parts: vec![part(Kind::Dlss, r"C:\G\nvngx_dlss.dll", "310.2.1.0")], ..Default::default() };
        assert_eq!((s.steps(&l), s.state(&l, false), s.state(&l, true)), (vec![Step::Dlss], State::Update, State::Open));
        // the order of the states
        let ac = Look { anticheat: Some("EAC".into()), broken: true, ..l.clone() };
        assert_eq!((s.state(&ac, true), s.state(&ac, false), s.state(&Look { broken: true, ..l.clone() }, false)), (State::Open, State::AntiCheat, State::Broken));
        assert_eq!((s.state(&Look::default(), false), s.state(&Look { at: 1, ..Default::default() }, true)), (State::Unread, State::Nothing));
        // the file inside the release may be older than its number
        s.known.real.insert("nvngx_dlss.dll".into(), "310.2.1.0".into());
        assert_eq!(s.state(&l, false), State::Fine);
        s.known.real.clear();
        // kept as it is, one kind at a time
        s.held.insert(l.key(), [Step::Dlss].into());
        l.opti = Some(Installed { source_version: Some("v0.9.4".into()), ..Default::default() });
        assert_eq!((s.steps(&l), s.newer(&l)), (vec![Step::Opti], vec![Step::Opti, Step::Dlss]));
        // a release DarkHub cannot use is not an update, and what is here already serves
        s.known.beyond = "v0.9.5".into();
        assert_eq!((s.opti(), s.steps(&l).len()), (None, 0));
        s.packs[0] = Some("v0.9.4".into());
        assert_eq!((s.opti(), s.steps(&l).len()), (Some("v0.9.4"), 0));
        // DLSS 1, 32 bits and other cards have nothing to update
        s.held.clear();
        for p in [part(Kind::Dlss, "nvngx_dlss.dll", "1.0.13.0"), Part { x64: false, ..part(Kind::Dlss, "nvngx_dlss.dll", "2.4.0.0") }, part(Kind::Xess, "libxess.dll", "1.0.0.0")] {
            assert!(s.newer(&Look { parts: vec![p], opti: None, ..l.clone() }).is_empty());
        }
        s.card = "AMD Radeon RX 9070".into();
        assert!(s.newer(&Look { opti: None, ..l.clone() }).is_empty());
    }

    #[test]
    fn each_card_gets_its_own_advice() {
        let game = |k: &[(Kind, &str)]| Look { at: 1, exe: Some("x.exe".into()), x64: true, parts: k.iter().map(|(k, v)| part(*k, "x", v)).collect(), ..Default::default() };
        let (dlss, fsr, fsr4, xess) = (game(&[(Kind::Dlss, "3.7")]), game(&[(Kind::Fsr, "2")]), game(&[(Kind::Dlss, "3.7"), (Kind::Fsr, "4.1.1")]), game(&[(Kind::Xess, "1.3")]));
        for (card, want) in [
            (Gpu::Nvidia, [None, Some("dlss"), None, Some("dlss")]),
            (Gpu::Rdna(4), [Some("fsr4"), Some("fsr4"), None, Some("fsr4")]),
            (Gpu::Rdna(2), [Some("fsr4"), Some("fsr4"), Some("fsr4"), Some("fsr4")]),
            (Gpu::Intel, [Some("xess"), Some("xess"), Some("xess"), None]),
            (Gpu::Gtx, [Some("fsr31"), None, None, None]),
            (Gpu::Unknown, [Some("fsr31"), None, None, None]),
        ] {
            assert_eq!([&dlss, &fsr, &fsr4, &xess].map(|l| offer(card, l).0), want, "{card:?}");
        }
        let (small, first) = (Look { x64: false, ..fsr.clone() }, game(&[(Kind::Dlss, "1.0.13")]));
        assert!(first.fixed() && !fsr.fixed() && !game(&[]).fixed());
        for l in [small.clone(), first, game(&[]), Look { opti: Some(Installed::default()), ..fsr.clone() }] {
            assert_eq!(offer(Gpu::Nvidia, &l).0, None);
        }
        // a game whose program was not found is not one of 32 bits
        let lost = offer(Gpu::Nvidia, &Look { exe: None, x64: false, ..fsr });
        assert!(lost.0.is_none() && lost.1 != offer(Gpu::Nvidia, &small).1);
    }

    #[test]
    fn asks_once_a_day() {
        let now = 100 * DAY;
        let k = |good, tried| Known { dlss: Seen { at: good, ..Default::default() }, opti: Seen { at: good, ..Default::default() }, tried, ..Default::default() }.due(now);
        assert!(k(0, 0) && !k(now - DAY / 2, now - DAY / 2) && k(now - 2 * DAY, now - DAY));
        assert!(!k(now - 2 * DAY, now - 60_000)); // it did not answer a minute ago
        assert!(k(now + DAY, now) && k(now - 1, now + DAY)); // the clock was wrong
    }

    #[test]
    fn a_slow_reading_does_not_bring_back_what_changed() {
        let l = Look { name: "A".into(), dir: r"C:\A".into(), at: 5, ..Default::default() };
        let mut s = Store { games: vec![l.clone()], ..Default::default() };
        s.put(Look { at: 4, broken: true, ..l.clone() });
        assert!(!s.games[0].broken);
        s.put(Look { at: 6, broken: true, ..l.clone() });
        assert!(s.games[0].broken);
        // the list follows the stores, and keeps what is known
        s.merge(vec![Look { name: "New name".into(), at: 0, broken: false, ..l.clone() }, Look { dir: r"C:\B".into(), ..Default::default() }]);
        assert!(s.games.len() == 2 && s.games[0].name == "New name" && s.games[0].broken && s.games[0].at == 6);
        assert!(s.named(r"c:\a\bin\x.exe").is_some_and(|l| l.name == "New name") && s.named("new \u{1f996} NAME").is_some() && s.named("x").is_none());
        assert_eq!(["Dino Park \u{1f996} Playtest", "\u{1f996}", "DOOM\u{2122} \u{904a}\u{622f}"].map(legible), ["Dino Park Playtest", "\u{1f996}", "DOOM\u{2122} \u{904a}\u{622f}"]);
    }

    /// One click: two to update, one that is open, one with anti-cheat, one kept as it is.
    #[test]
    fn a_batch_does_what_it_can_and_says_the_rest() {
        let d = temp("batch");
        let (pack, nv) = (d.join("pack"), d.join("nv"));
        package(&pack, "v2");
        write(nv.join("nvngx_dlss.dll"), fake([310, 9, 16, 0]));
        // the number of the release is higher than the one of this file
        write(nv.join("nvngx_dlssg.dll"), fake([310, 9, 1, 0]));
        let game = |n: &str| {
            let g = d.join("games").join(n);
            program(&g.join("game.exe"));
            write(g.join("nvngx_dlss.dll"), fake([310, 2, 1, 0]));
            write(g.join("nvngx_dlssg.dll"), fake([310, 2, 1, 0]));
            Look { name: n.into(), dir: g, ..Default::default() }
        };
        let all = ["One", "Two", "Open", "Guarded", "Kept"].map(game);
        std::fs::create_dir(all[3].dir.join("EasyAntiCheat")).unwrap();
        let _one = alone(Store { games: all.iter().map(look).collect(), card: "NVIDIA GeForce RTX 5060".into(), known: known("v310.9.16", "v1"), held: [(all[4].key(), [Step::Dlss].into())].into(), ..Default::default() });
        let old = d.join("old");
        package(&old, "v1");
        install(&all[0].key(), &Choice::default(), None, false, &|_| Ok(old.clone())).unwrap();
        change(|s| s.known.opti = seen("v2"));
        assert_eq!(load().waiting.len(), 3);
        assert_eq!(load().steps(load().find(&all[0].key()).unwrap()), [Step::Opti, Step::Dlss]);
        let get = |w: &Want| Ok(match w {
            Want::Opti(_) => pack.clone(),
            Want::Dlss(n) => nv.join(n),
        });
        let list = || load().games.iter().filter(|l| load().state(l, false) == State::Update).map(|l| (l.key(), load().steps(l))).collect::<Vec<_>>();
        let quiet = |_: Event| {};
        let before = tree(&d.join("games"));
        // stopped or without internet: nothing changed in any game
        let stop = AtomicBool::new(false);
        let r = run(&list(), false, &stop, &|w| { stop.store(true, Relaxed); get(w) }, &quiet);
        assert!(r.stopped && r.done == 0);
        let r = run(&list(), false, &AtomicBool::new(false), &|_| Err(fail("caiu", "down")), &quiet);
        assert!(r.done == 0 && r.left.len() == 3 && r.left.iter().all(|l| l.1.en == "down"));
        assert_eq!(tree(&d.join("games")), before);
        // one of them is open: a small program of Windows, copied into its folder
        let open = all[2].dir.join("bin").join("running.exe");
        std::fs::create_dir_all(open.parent().unwrap()).unwrap();
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &open).unwrap();
        let mut p = dh_core::proc::hidden(&open).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        assert_eq!(super::open(&load().games), [all[2].key()].into());
        let said = std::cell::RefCell::new(vec![]);
        let guarded = [list(), vec![(all[3].key(), vec![Step::Dlss])]].concat();
        let r = run(&guarded, false, &AtomicBool::new(false), &get, &|e| if let Event::Did(k, x, changed) = e { said.borrow_mut().push((k, x.is_ok() == changed)) });
        let _ = (p.kill(), p.wait());
        assert_eq!((r.done, r.left.iter().map(|l| l.0.as_str()).collect::<Vec<_>>()), (2, vec!["Open", "Guarded"]));
        assert!(said.borrow().len() == 4 && said.borrow().iter().all(|s| s.1) && r.part == 0);
        // only the open one is left, and nothing asks for the file that has no newer version
        assert_eq!(load().waiting, [all[2].key()].into());
        let one = load().find(&all[0].key()).unwrap().clone();
        assert_eq!((one.opti.unwrap().source_version.as_deref(), one.parts[0].kept.as_deref()), (Some("v2"), Some("310.2.1.0")));
        assert_eq!(fsx::file_version(&all[3].dir.join("nvngx_dlss.dll")).as_deref(), Some("310.2.1.0"));
        assert_eq!(fsx::file_version(&all[4].dir.join("nvngx_dlss.dll")).as_deref(), Some("310.2.1.0"));
        // closed: now it goes, and the count is at zero
        let r = run(&list(), false, &AtomicBool::new(false), &get, &quiet);
        assert!(r.done == 1 && r.left.is_empty() && load().waiting.is_empty(), "{r:?}");
        // the way back of everything
        for g in &all[..3] {
            dlss::restore(&g.dir).unwrap();
        }
        take_out(&all[0].key(), None).unwrap();
        std::fs::remove_dir_all(all[0].dir.join("OptiScaler_Backups")).unwrap();
        std::fs::remove_file(&open).unwrap();
        let (now, before): (Vec<_>, Vec<_>) = (tree(&d.join("games")), before.into_iter().filter(|f| !fsx::inside(&f.0, &all[0].dir)).collect());
        assert_eq!(now.iter().filter(|f| !fsx::inside(&f.0, &all[0].dir)).cloned().collect::<Vec<_>>(), before);
        assert_eq!(find(&all[0].dir, |_| true).iter().map(|f| name_of(f)).collect::<Vec<_>>(), ["game.exe", "nvngx_dlss.dll", "nvngx_dlssg.dll"]);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_download_that_fails_leaves_out_only_the_games_that_need_it() {
        let d = temp("missing");
        let new = d.join("new.dll");
        write(new.clone(), fake([310, 9, 16, 0]));
        let game = |n: &str, files: &[&str]| {
            let dir = d.join(n);
            program(&dir.join("game.exe"));
            files.iter().for_each(|f| write(dir.join(f), fake([310, 2, 1, 0])));
            look(&Look { name: n.into(), dir, ..Default::default() })
        };
        let all = [game("One", &["nvngx_dlss.dll"]), game("Both", &["nvngx_dlss.dll", "nvngx_dlssg.dll"])];
        let _one = alone(Store { games: all.to_vec(), card: "NVIDIA GeForce RTX 5060".into(), known: known("v310.9.16", "v1"), ..Default::default() });
        let list: Vec<_> = all.iter().map(|l| (l.key(), vec![Step::Dlss])).collect();
        let get = |w: &Want| if *w == Want::Dlss("nvngx_dlssg.dll".into()) { Err(fail("caiu", "down")) } else { Ok(new.clone()) };
        let r = run(&list, false, &AtomicBool::new(false), &get, &|_| {});
        assert_eq!((r.done, r.left.iter().map(|l| l.0.as_str()).collect::<Vec<_>>()), (1, vec!["Both"]));
        assert_eq!([0, 1].map(|n| fsx::file_version(&all[n].dir.join("nvngx_dlss.dll")).unwrap()), ["310.9.16.0", "310.2.1.0"]);
        // OptiScaler went in and DLSS did not: the game is not as it was
        let pack = d.join("pack");
        package(&pack, "v1");
        let asked = std::cell::Cell::new(0);
        let get = |w: &Want| match w {
            Want::Opti(_) => Ok(pack.clone()),
            // both files come, and one is not there any more when its turn comes
            Want::Dlss(_) if asked.replace(asked.get() + 1) < 2 => Ok(new.clone()),
            Want::Dlss(_) => Err(fail("caiu", "down")),
        };
        let said = std::cell::Cell::new(false);
        let r = run(&[(all[1].key(), vec![Step::Opti, Step::Dlss])], false, &AtomicBool::new(false), &get, &|e| if let Event::Did(_, Err(_), true) = e { said.set(true) });
        assert!((r.done, r.part, r.left.len()) == (0, 1, 1) && said.get(), "{r:?}");
        // one that updated itself after it was read, and then nothing went in: DarkHub did not change it
        write(all[0].dir.join("nvngx_dlss.dll"), fake([310, 3, 0, 0]));
        let r = run(&list[..1], false, &AtomicBool::new(false), &|_| Err(fail("caiu", "down")), &|_| {});
        assert!((r.done, r.part, r.left.len()) == (0, 0, 1), "{r:?}");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn looking_after_a_game_takes_what_is_installed() {
        let i = Installed { loader: "winmm.dll".into(), upscaler: "fsr31".into(), input_choice: "auto".into(), ..Default::default() };
        let l = Look { target: r"C:\G\bin".into(), opti: Some(i), ..Default::default() };
        let mut o = library::Opti::default();
        look_after(&mut o, &Look { by_hand: true, ..l.clone() }, true);
        assert!(o.apply_on_launch && !o.enabled);
        look_after(&mut o, &l, true);
        assert_eq!((o.enabled, o.target_dir.as_str(), o.loader.as_str(), o.upscaler.as_str()), (true, r"C:\G\bin", "winmm.dll", "fsr31"));
        look_after(&mut o, &l, false);
        assert!(!o.apply_on_launch && o.enabled);
    }

    /// Reads the games of this PC and says how long it takes. Changes nothing.
    #[test]
    #[ignore = "reads the games of this PC"]
    fn real_games() {
        let _one = alone(Store::default());
        let t = std::time::Instant::now();
        let all = places();
        println!("{} places in {:?}, card {}", all.len(), t.elapsed(), card());
        for l in &all {
            let t = std::time::Instant::now();
            let l = look(l);
            println!("{} {:?} target {} exe {:?}", l.name, t.elapsed(), l.target.display(), l.exe);
            l.parts.iter().for_each(|p| println!("   {} {:?} kept {:?}", p.kind.name(), p.version, p.kept));
            println!("   opti {:?} by hand {} broken {} anticheat {:?} old {:?}", l.opti, l.by_hand, l.broken, l.anticheat, l.old);
        }
        let (k, bad) = check(&Known::default(), true);
        println!("{k:?} {bad:?}");
    }
}
