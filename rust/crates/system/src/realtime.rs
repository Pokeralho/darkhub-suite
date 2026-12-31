//! Works while DarkHub is open: frees memory when it runs short, holds back unwanted programs, and checks files that
//! arrive in the watched folders.
use crate::{clam, feeds, memory, pulse, quarantine};
use dh_core::settings;
use eframe::egui::{Context, ViewportId};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading as th;
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Rule {
    pub name: String,
    /// "lower", "close", or "keep": never touched.
    pub action: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Optimizer {
    pub enabled: bool,
    pub smart: bool,
    /// Holds back, for a while, who takes the processor from the program in use.
    pub balance: bool,
    pub memory: bool,
    /// Empties the cache of Windows in a game.
    pub cache: bool,
    pub memory_threshold_pct: u32,
    pub min_process_mb: u32,
    pub cooldown_min: u32,
    pub rules: Vec<Rule>,
}
impl Default for Optimizer {
    fn default() -> Self {
        Self { enabled: false, smart: true, balance: true, memory: true, cache: false, memory_threshold_pct: 15, min_process_mb: 150, cooldown_min: 10, rules: vec![] }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Protection {
    pub enabled: bool,
    pub folders: Vec<String>,
    pub clamav: bool,
    pub auto_quarantine: bool,
    pub max_file_mb: u32,
    pub allow_hashes: Vec<String>,
    /// Where each trusted file was, to show it by name.
    pub trusted_names: HashMap<String, String>,
}
impl Default for Protection {
    fn default() -> Self {
        Self { enabled: false, folders: vec![], clamav: false, auto_quarantine: true, max_file_mb: 200, allow_hashes: vec![], trusted_names: HashMap::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Config {
    pub optimizer: Optimizer,
    pub protection: Protection,
    /// What was on (protection, optimizer) when both were switched off together.
    paused: (bool, bool),
}

/// `name.exe`, when a rule may use it: not a part of Windows and not DarkHub.
pub fn rule_name(raw: &str) -> Option<String> {
    let n = raw.trim();
    let n = if n.to_lowercase().ends_with(".exe") { n.to_string() } else { format!("{n}.exe") };
    let stem = &n[..n.len() - 4];
    let ok = (1..=64).contains(&stem.chars().count()) && stem.chars().all(|c| c.is_alphanumeric() || "_ .+()-".contains(c)) && !memory::critical(stem) && !stem.to_lowercase().starts_with("darkhub");
    ok.then_some(n)
}

impl Config {
    /// The options as they were typed. The switch is another control, and may have changed meanwhile.
    pub fn options(&mut self, n: Optimizer) {
        self.optimizer = Optimizer { enabled: self.optimizer.enabled, ..n };
    }

    /// All but the check of files, which may need a download first. True: turn it on too.
    fn turn_all(&mut self, on: bool) -> bool {
        if on {
            self.optimizer.enabled |= self.paused.1;
            return self.paused.0 || !self.paused.1;
        }
        self.paused = (self.protection.enabled, self.optimizer.enabled);
        (self.protection.enabled, self.optimizer.enabled) = (false, false);
        false
    }

    fn clean(mut self) -> Self {
        let o = &mut self.optimizer;
        o.memory_threshold_pct = o.memory_threshold_pct.clamp(5, 40);
        o.min_process_mb = o.min_process_mb.clamp(50, 2000);
        o.cooldown_min = o.cooldown_min.clamp(2, 120);
        let mut seen = HashSet::new();
        o.rules.retain_mut(|r| rule_name(&r.name).is_some_and(|n| {
            r.name = n;
            matches!(r.action.as_str(), "lower" | "close" | "keep") && seen.insert(r.name.to_lowercase())
        }));
        o.rules.truncate(64);
        let p = &mut self.protection;
        p.max_file_mb = p.max_file_mb.clamp(10, 2048);
        p.folders.retain(|f| Path::new(f).is_absolute() && f.len() < 260);
        p.folders.truncate(12);
        let n = p.allow_hashes.len().saturating_sub(500);
        p.allow_hashes.drain(..n);
        p.trusted_names.retain(|h, _| p.allow_hashes.contains(h));
        self
    }
}

/// What the check of files can do as it is now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Guard {
    Off,
    /// On, with nothing to compare a file with.
    Blind,
    /// On, with no folder to watch.
    Nowhere,
    On,
}
/// `known`: bad files in the lists that are on.
pub fn guard(p: &Protection, known: usize, clam: bool) -> Guard {
    match () {
        () if !p.enabled => Guard::Off,
        () if known == 0 && !clam => Guard::Blind,
        () if p.folders.is_empty() => Guard::Nowhere,
        () => Guard::On,
    }
}
/// ClamAV is wanted, installed, and has its list of viruses.
pub fn clam_ready(p: &Protection) -> bool {
    p.clamav && clam::installed() && clam::database().is_some()
}

/// The Electron edition's choices, switched off: it may still be running, and nothing acts before being turned on here.
fn import(old: &[u8]) -> Config {
    let mut c = serde_json::from_slice::<Config>(old).unwrap_or_default();
    c.optimizer.enabled = false;
    c.protection.enabled = false;
    c
}

/// Where Windows keeps this folder: OneDrive and the user can move it.
fn known(id: &windows::core::GUID) -> Option<String> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast()));
        s
    }
}

pub fn downloads() -> Option<String> {
    known(&FOLDERID_Downloads)
}

/// Where the things of the person are, also when they were moved to another drive.
pub fn personal() -> Vec<PathBuf> {
    [FOLDERID_Documents, FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Music, FOLDERID_Videos].iter().filter_map(known).map(PathBuf::from).collect()
}

fn usual_folders() -> Vec<String> {
    [FOLDERID_Downloads, FOLDERID_Desktop].iter().filter_map(known).collect()
}

fn load() -> Config {
    if settings::data_dir().join("realtime.json").is_file() {
        return settings::load::<Config>("realtime").clean();
    }
    let old = settings::electron_dir().join("realtime.json");
    let mut c = import(&std::fs::read(old).unwrap_or_default());
    if c.protection.folders.is_empty() {
        c.protection.folders = usual_folders();
    }
    c.clean()
}

/// Something that happened: `rt.ev.<kind>` with its values.
#[derive(Serialize, Deserialize, Clone)]
pub struct Event {
    pub at: i64,
    pub kind: String,
    pub vars: Vec<(String, String)>,
}

struct Pending {
    size: u64,
    time: Option<SystemTime>,
    since: Instant,
    checks: u32,
    manual: bool,
}

#[derive(Default)]
pub struct Counters {
    pub trims: AtomicU64,
    pub freed: AtomicU64,
    pub cache: AtomicU64,
    pub rules: AtomicU64,
    pub scanned: AtomicU64,
    pub detections: AtomicU64,
}

/// What stops the check of files from doing its work.
#[derive(Clone, PartialEq, Debug)]
pub enum Problem {
    /// This folder cannot be watched, and why.
    Folder(String, String),
    /// A threat that could not be isolated: the file, why, what it is and its hash.
    File(String, String, String, String),
    Clam(String),
}

pub struct Engine {
    /// Held only for moments: the window reads it on every frame.
    config: Mutex<Config>,
    pub log: Mutex<VecDeque<Event>>,
    pub count: Counters,
    pending: Mutex<HashMap<PathBuf, Pending>>,
    /// Bumped when the watched folders change; watchers of an older number stop.
    watch: AtomicU64,
    pub setup: AtomicBool,
    started: AtomicBool,
    pub problem: Mutex<Option<Problem>>,
    /// Is there something to compare files with? 0: nobody looked yet, 1: no, 2: yes.
    able: AtomicU8,
    lowered: Mutex<Vec<Held>>,
    /// DarkHub is closing: nothing else is held back.
    ending: AtomicBool,
    /// Looks that a page still wants.
    want: AtomicU8,
    /// The thread that looks, to wake it up.
    hand: OnceLock<std::thread::Thread>,
    pub live: Mutex<Option<Live>>,
}

/// What the page of the optimizer shows of the last look.
#[derive(Clone)]
pub struct Live {
    /// The whole processor, 0 to 100. `None` in the first look.
    pub cpu: Option<f32>,
    /// Available and total.
    pub ram: (u64, u64),
    pub lists: Option<memory::Lists>,
    /// The window in front takes the whole screen.
    pub playing: bool,
    pub held: usize,
    pub heavy: Vec<pulse::Heavy>,
}

/// One collection of memory, until it is known what came back.
struct Collected {
    at: f64,
    /// Available before it.
    free: u64,
    from: Vec<(pulse::Key, u64)>,
    said: bool,
}
/// Times are of `pulse::clock`.
#[derive(Default)]
struct Gc {
    next: f64,
    backoff: u32,
    last: Option<Collected>,
    /// The cache: not before this, how much since the last line, and when the next line may come.
    cache: f64,
    emptied: u64,
    told: f64,
    warned: f64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

pub static ENGINE: LazyLock<Arc<Engine>> = LazyLock::new(|| {
    Arc::new(Engine {
        config: Mutex::new(load()),
        log: Mutex::new(settings::load::<Vec<Event>>("realtime-log").into()),
        count: Counters::default(),
        pending: Mutex::default(),
        watch: AtomicU64::new(0),
        setup: AtomicBool::new(false),
        started: AtomicBool::new(false),
        problem: Mutex::default(),
        able: AtomicU8::new(0),
        lowered: Mutex::default(),
        ending: AtomicBool::new(false),
        want: AtomicU8::new(0),
        hand: OnceLock::new(),
        live: Mutex::default(),
    })
});

const RISKY: [&str; 50] = [
    "exe", "dll", "scr", "com", "pif", "cpl", "msi", "msp", "sys", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "lnk", "jar", "zip", "rar", "7z", "cab", "iso", "img", "vhd", "vhdx", "docm", "xlsm",
    "pptm", "dotm", "xlam", "one", "chm", "reg", "appx", "msix", "appxbundle", "msixbundle", "url", "gz", "xz", "tar", "bin", "apk", "pdf", "rtf",
];

fn worth_checking(p: &Path) -> bool {
    let n = p.file_name().unwrap_or_default().to_string_lossy();
    !n.starts_with("~$") && p.extension().is_some_and(|e| RISKY.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

impl Engine {
    pub fn config(&self) -> Config {
        lock(&self.config).clone()
    }

    /// Counts at once; the file is written on another thread, because the window calls this.
    pub fn set(&self, f: impl FnOnce(&mut Config)) {
        let mut c = lock(&self.config);
        let old = (c.protection.enabled, c.protection.folders.clone());
        let mut n = c.clone();
        f(&mut n);
        *c = n.clean();
        if old != (c.protection.enabled, c.protection.folders.clone()) {
            self.watch.fetch_add(1, Relaxed);
        }
        settings::save_later("realtime", &*c);
    }

    /// The check of files, with something to compare them with and somewhere to look. May download: never from the window.
    pub fn turn_on(&self) -> Result<(), String> {
        if feeds::known() == 0 && !clam_ready(&self.config().protection) {
            feeds::use_hashes()?;
        }
        self.set(|c| {
            c.protection.enabled = true;
            if c.protection.folders.is_empty() {
                c.protection.folders = usual_folders();
            }
        });
        self.look();
        Ok(())
    }

    /// How the check of files is, for every page and frame. `None`: on, and nobody looked yet if it has lists.
    pub fn guard(&self) -> Option<Guard> {
        let c = lock(&self.config);
        match self.able.load(Relaxed) {
            0 if c.protection.enabled => None,
            n => Some(guard(&c.protection, usize::from(n == 2), false)),
        }
    }
    /// Looks at the lists on the disk for `guard`: never from the window.
    pub fn look(&self) -> usize {
        let known = feeds::known();
        self.able.store(if known > 0 || clam_ready(&self.config().protection) { 2 } else { 1 }, Relaxed);
        known
    }

    /// Both off, or on again as they were; without a "before", the protection. May download: never from the window.
    pub fn turn_all(&self, on: bool) -> Result<(), String> {
        let mut files = false;
        self.set(|c| files = c.turn_all(on));
        if files { self.turn_on() } else { Ok(()) }
    }

    pub fn event(&self, kind: &'static str, vars: Vec<(&'static str, String)>) {
        let mut l = lock(&self.log);
        l.push_front(Event { at: crate::now(), kind: kind.into(), vars: vars.into_iter().map(|(k, v)| (k.into(), v)).collect() });
        l.truncate(200);
        self.keep(&l);
    }

    /// The history survives closing DarkHub.
    fn keep(&self, l: &VecDeque<Event>) {
        if self.started.load(Relaxed) {
            settings::save_later("realtime-log", l);
        }
    }

    /// A file that was only reported is not in its folder any more: "quarantined", or "gone" when somebody else took it.
    pub fn settle(&self, file: &str, now: &str) {
        let mut l = lock(&self.log);
        l.iter_mut().filter(|e| e.kind == "detected" && e.vars.iter().any(|v| v.0 == "f" && v.1 == file)).for_each(|e| e.kind = now.into());
        self.keep(&l);
        drop(l);
        lock(&self.problem).take_if(|p| matches!(p, Problem::File(f, ..) if f == file));
    }

    /// Isolates what was recognized there, and nothing else that has its name now.
    pub fn isolate(&self, file: &str, detection: &str, hash: &str) -> Result<(), String> {
        let r = if missing(Path::new(file)) { Err("gone".into()) } else { quarantine::add(Path::new(file), "DarkHub", detection, hash).map(drop) };
        match &r {
            Ok(()) => self.settle(file, "quarantined"),
            Err(e) if e == "other-file" || missing(Path::new(file)) => {
                self.settle(file, "gone");
                return Err(if e == "other-file" { e.clone() } else { "gone".into() });
            }
            Err(_) => {}
        }
        r
    }

    /// DarkHub is closing.
    pub fn end(&self) {
        self.ending.store(true, Relaxed);
        self.give_back();
    }

    /// Every program gets back the priority it had.
    pub fn give_back(&self) {
        self.release(|_| true);
    }

    /// Checks these files now, whatever their type, and always says the result.
    pub fn check(&self, files: Vec<PathBuf>) {
        let mut p = lock(&self.pending);
        for f in files {
            p.insert(f, Pending { size: 0, time: None, since: Instant::now(), checks: 0, manual: true });
        }
    }

    /// False when it was trusted already.
    pub fn trust(&self, hash: &str, file: &str) -> bool {
        let mut new = false;
        self.set(|c| {
            let p = &mut c.protection;
            new = !p.allow_hashes.iter().any(|h| h == hash);
            if new {
                p.allow_hashes.push(hash.into());
            }
            p.trusted_names.insert(hash.into(), file.into());
        });
        new
    }

    pub fn distrust(&self, hash: &str) {
        self.set(|c| c.protection.allow_hashes.retain(|h| h != hash));
    }

    /// Two threads for as long as DarkHub is open. They sleep unless something is turned on.
    pub fn start(self: &Arc<Self>, ctx: &Context) {
        if self.started.swap(true, Relaxed) {
            return;
        }
        let (e, c) = (self.clone(), ctx.clone());
        let hand = std::thread::spawn(move || e.optimize(&c));
        let _ = self.hand.set(hand.thread().clone());
        let (e, c) = (self.clone(), ctx.clone());
        std::thread::spawn(move || {
            // hashing a download gives way to a game; `optimize` does not: with the processor full it has to work
            dh_core::work::quiet();
            e.look();
            e.protect(&c);
        });
    }

    /// A page is showing what is running: look, even with the optimizer off. Called in every frame that shows it.
    pub fn follow(&self) {
        if self.want.swap(3, Relaxed) == 0 && let Some(t) = self.hand.get() {
            t.unpark();
        }
    }

    fn optimize(&self, ctx: &Context) {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let (mut mind, mut room) = (pulse::Mind::default(), vec![]);
        let mut gc = Gc::default();
        // whom a rule already found
        let mut seen: HashSet<(pulse::Key, bool)> = HashSet::new();
        let mut looks = 0u32;
        loop {
            // the first two come fast, so that the page opens with numbers
            std::thread::park_timeout(Duration::from_millis(if looks == 1 { 500 } else { 2000 }));
            let c = self.config().optimizer;
            let shown = self.want.try_update(Relaxed, Relaxed, |n| Some(n.saturating_sub(1))).is_ok_and(|n| n > 0);
            if !c.enabled {
                // turning it off gives every program its priority back
                self.give_back();
                mind.let_go();
                seen.clear();
                gc = Gc::default();
                if !shown {
                    (mind, looks) = (pulse::Mind::default(), 0);
                    continue;
                }
            }
            let Some(l) = pulse::look(&mut room) else { continue };
            looks = looks.saturating_add(1);
            let front = memory::front();
            let rules = rules(&c);
            let keep: HashSet<String> = rules.iter().filter(|r| r.1 == "keep").map(|r| r.0.clone()).collect();
            let step = mind.step(&l, front, &keep, threads);
            if c.enabled {
                self.apply_rules(&l, &rules, &mut seen);
                if c.balance {
                    self.balance(&mut mind, step.hold, &step.free);
                } else {
                    self.release(|h| !h.rule);
                    mind.let_go();
                }
                if c.memory {
                    self.collect(&mut gc, &mut mind, &l, &c, &keep);
                    for (name, more, minutes) in step.leaks {
                        self.event("leak", vec![("name", name), ("mb", (more >> 20).to_string()), ("min", minutes.to_string())]);
                    }
                }
                if c.cache && front.whole {
                    self.cache(&mut gc, l.at);
                }
            }
            if shown {
                let held: HashSet<pulse::Key> = lock(&self.lowered).iter().map(|h| h.key).collect();
                let ram = memory::available().unwrap_or_default();
                let live = Live { cpu: mind.cpu, ram, lists: memory::lists(), playing: front.whole, held: held.len(), heavy: mind.heavy(&l, &held, ram.1, 8) };
                *lock(&self.live) = Some(live);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
    }

    fn apply_rules(&self, l: &pulse::Look, rules: &HashMap<String, String>, seen: &mut HashSet<(pulse::Key, bool)>) {
        let alive: HashSet<pulse::Key> = l.procs.iter().map(pulse::Seen::key).collect();
        seen.retain(|s| alive.contains(&s.0));
        lock(&self.lowered).retain(|h| alive.contains(&h.key));
        // the ones whose rule was removed
        for key in self.release(|h| h.rule && rules.get(&h.name).is_none_or(|a| a != "lower")) {
            seen.remove(&(key, false));
        }
        for p in &l.procs {
            let name = p.name.to_lowercase();
            let Some(action) = rules.get(&name).filter(|a| *a != "keep") else { continue };
            let close = action == "close";
            if !seen.insert((p.key(), close)) || memory::critical(&name) {
                continue;
            }
            let done = if close { end(p.key()) } else { self.hold(p.key(), &name, true) };
            if done {
                self.count.rules.fetch_add(1, Relaxed);
                self.event(if close { "closed" } else { "lowered" }, vec![("name", p.name.clone())]);
            }
        }
    }

    fn balance(&self, mind: &mut pulse::Mind, hold: Vec<(pulse::Key, String, f32)>, free: &[pulse::Key]) {
        self.release(|h| !h.rule && free.contains(&h.key));
        for (key, name, cpu) in hold {
            if self.hold(key, &name.to_lowercase(), false) {
                self.count.rules.fetch_add(1, Relaxed);
                self.event("hog", vec![("name", name), ("pct", format!("{cpu:.0}"))]);
            } else {
                mind.locked(key);
            }
        }
    }

    /// The collection of memory: only when it runs short, from who does nothing first, and it learns whose comes right back.
    fn collect(&self, gc: &mut Gc, mind: &mut pulse::Mind, l: &pulse::Look, c: &Optimizer, keep: &HashSet<String>) {
        let Some((free, all)) = memory::available() else { return };
        if let Some(g) = &mut gc.last {
            if !g.said {
                g.said = true;
                let freed = free.saturating_sub(g.free);
                // little to gain: ask less often
                gc.backoff = if freed < 64 << 20 { (gc.backoff * 2).clamp(1, 32) } else { 1 };
                gc.next = l.at + f64::from((c.cooldown_min * gc.backoff).min(60.max(c.cooldown_min))) * 60.0;
                self.count.trims.fetch_add(1, Relaxed);
                self.count.freed.fetch_add(freed, Relaxed);
                self.event("trim", vec![("mb", (freed >> 20).to_string()), ("n", g.from.len().to_string()), ("pct", (g.free * 100 / all.max(1)).to_string())]);
            }
            if l.at - g.at >= 60.0 {
                let now: HashMap<pulse::Key, u64> = l.procs.iter().map(|p| (p.key(), p.set)).collect();
                for (key, had) in &g.from {
                    if now.get(key).is_some_and(|n| n * 10 >= had * 7) {
                        mind.rest(*key, l.at + 3600.0);
                    }
                }
                gc.last = None;
            }
        }
        let line = u64::from(c.memory_threshold_pct) * all / 100;
        if gc.last.is_none() && l.at >= gc.next && free < line {
            let from: Vec<_> = mind.spare(l, u64::from(c.min_process_mb) << 20, line + all / 20 - free, keep).into_iter().filter(|p| memory::empty(p.0.0)).collect();
            gc.next = l.at + 60.0;
            if !from.is_empty() {
                gc.last = Some(Collected { at: l.at, free, from, said: false });
            }
        }
        if l.at >= gc.warned && let Some(pct) = memory::promised().filter(|p| *p >= 92) && let Some(p) = l.procs.iter().max_by_key(|p| p.private) {
            gc.warned = l.at + 1800.0;
            let t = dh_core::i18n::I18n::new(settings::lang());
            dh_core::sys::notify(t.tx("A memória do PC está no fim", "The memory of the PC is running out"), &format!("{} {} ({}).", t.tx("Programas podem fechar sozinhos. Salve o que está fazendo. Quem mais usa:", "Programs may close by themselves. Save your work. The one that uses the most:"), p.name, t.bytes(p.private as f64)), true);
            self.event("commit", vec![("pct", pct.to_string()), ("name", p.name.clone()), ("mb", (p.private >> 20).to_string())]);
        }
    }

    /// In a game, when almost nothing is empty and Windows holds much for later.
    fn cache(&self, gc: &mut Gc, now: f64) {
        const LOW: u64 = 1 << 30;
        if now < gc.cache || !memory::lists().is_some_and(|l| l.free < LOW && l.cache > 2 * LOW) {
            return;
        }
        gc.cache = now + 60.0;
        if let Some(b) = memory::empty_cache(LOW) {
            self.count.cache.fetch_add(b, Relaxed);
            gc.emptied += b;
            // it may be many times in one game: one line for each half an hour
            if now >= gc.told {
                gc.told = now + 1800.0;
                self.event("cache", vec![("mb", (std::mem::take(&mut gc.emptied) >> 20).to_string())]);
            }
        }
    }

    fn hold(&self, key: pulse::Key, name: &str, rule: bool) -> bool {
        let mut l = lock(&self.lowered);
        if self.ending.load(Relaxed) {
            return false;
        }
        if let Some(h) = l.iter_mut().find(|h| h.key == key) {
            h.rule |= rule; // a rule keeps what was only for a while
            return false;
        }
        lower(key, rule).map(|was| l.push(Held { key, was, name: name.into(), rule })).is_some()
    }
    /// Gives these their priority back.
    fn release(&self, which: impl Fn(&Held) -> bool) -> Vec<pulse::Key> {
        let out: Vec<Held> = lock(&self.lowered).extract_if(.., |h| which(h)).collect();
        out.iter().for_each(restore_priority);
        out.iter().map(|h| h.key).collect()
    }

    fn protect(self: &Arc<Self>, ctx: &Context) {
        let mut generation = u64::MAX;
        let mut hashes = HashMap::new();
        let mut stamp = None;
        let mut cache: HashMap<PathBuf, (u64, Option<SystemTime>)> = HashMap::new();
        let mut waiting: Vec<(PathBuf, bool, String)> = vec![];
        let mut since = Instant::now();
        let mut next_update = Instant::now() + Duration::from_secs(120);
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let c = self.config().protection;
            let g = self.watch.load(Relaxed);
            if g != generation {
                generation = g;
                *lock(&self.problem) = None;
                for f in c.folders.iter().filter(|_| c.enabled) {
                    let (e, f) = (self.clone(), f.clone());
                    std::thread::spawn(move || {
                        while let Err(x) = watch(&e, Path::new(&f), g) {
                            *lock(&e.problem) = Some(Problem::Folder(f.clone(), x));
                            // a disk that was unplugged may come back
                            for _ in 0..10 {
                                std::thread::sleep(Duration::from_millis(500));
                                if e.watch.load(Relaxed) != g {
                                    return;
                                }
                            }
                        }
                    });
                }
            }
            if c.enabled && c.clamav && clam::installed() && !self.setup.load(Relaxed) && Instant::now() > next_update {
                next_update = Instant::now() + Duration::from_secs(3600);
                if clam::database().is_none_or(|t| crate::now() - t > 86_400_000) && !self.setup.swap(true, Relaxed) {
                    let e = self.clone();
                    std::thread::spawn(move || {
                        if let Err(x) = clam::update(&AtomicBool::new(false), |_| {}) {
                            e.event("clamStale", vec![("e", x)]);
                        }
                        e.setup.store(false, Relaxed);
                    });
                }
            }
            let ready = self.settled(c.enabled);
            if ready.is_empty() && waiting.is_empty() {
                continue;
            }
            let now = ["security-feeds", "security-rules"].map(|n| std::fs::metadata(settings::data_dir().join(format!("{n}.json"))).and_then(|m| m.modified()).ok());
            if stamp != Some(now) {
                stamp = Some(now);
                hashes = feeds::hashes();
                self.look();
            }
            for (path, manual) in ready {
                let unread = |e: &Self| if manual { e.event("scanUnread", vec![("f", path.display().to_string())]) };
                let Ok(m) = std::fs::metadata(&path) else {
                    unread(self);
                    continue;
                };
                let key = (m.len(), m.modified().ok());
                if !manual && cache.get(&path) == Some(&key) {
                    continue;
                }
                let name = path.display().to_string();
                if m.len() > u64::from(c.max_file_mb) << 20 {
                    if manual {
                        self.event("scanSkipped", vec![("mb", c.max_file_mb.to_string()), ("f", name)]);
                    }
                    continue;
                }
                let Ok(h) = dh_core::web::sha256_file(&path) else {
                    unread(self);
                    continue;
                };
                if cache.len() > 4000 {
                    cache.clear();
                }
                cache.insert(path.clone(), key);
                self.count.scanned.fetch_add(1, Relaxed);
                if c.allow_hashes.contains(&h) {
                    if manual {
                        self.event("scanTrusted", vec![("f", name)]);
                    }
                } else if let Some(d) = hashes.get(&h) {
                    self.threat(&c, &path, &h, "hash", d);
                } else if c.clamav && clam::installed() && clam::database().is_some() {
                    if waiting.is_empty() {
                        since = Instant::now();
                    }
                    waiting.push((path, manual, h));
                } else if manual {
                    self.event(if feeds::known() == 0 { "scanNoLists" } else { "scanHashOnly" }, vec![("f", name)]);
                }
                ctx.request_repaint_of(ViewportId::ROOT);
            }
            // loading the database takes longer than checking: files go in groups
            if !waiting.is_empty() && (waiting.len() >= 32 || since.elapsed() > Duration::from_secs(4)) {
                let files: Vec<PathBuf> = waiting.iter().map(|w| w.0.clone()).collect();
                match clam::scan(&files, &AtomicBool::new(false)) {
                    Ok(found) => {
                        lock(&self.problem).take_if(|p| matches!(p, Problem::Clam(_)));
                        for (p, manual, h) in &waiting {
                            if let Some(d) = found.get(&p.display().to_string().to_lowercase()) {
                                self.threat(&c, p, h, "ClamAV", d);
                            } else if *manual {
                                self.event("scanClean", vec![("f", p.display().to_string())]);
                            }
                        }
                    }
                    Err(e) => {
                        waiting.iter().filter(|w| w.1).for_each(|w| self.event("scanHashOnly", vec![("f", w.0.display().to_string())]));
                        *lock(&self.problem) = Some(Problem::Clam(e));
                    }
                }
                waiting.clear();
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
    }

    fn threat(&self, c: &Protection, path: &Path, hash: &str, engine: &str, detection: &str) {
        self.count.detections.fetch_add(1, Relaxed);
        let vars = vec![("d", detection.to_string()), ("f", path.display().to_string()), ("h", hash.to_string())];
        let t = dh_core::i18n::I18n::new(settings::lang());
        // the file is about to leave its folder, maybe with DarkHub's window hidden: say so
        let tell = |done: bool| {
            let what = if done { t.tx("foi para a quarentena do DarkHub.", "went to DarkHub's quarantine.") } else { t.tx("continua na pasta. Abra Tempo real para isolar.", "is still in its folder. Open Real time to isolate it.") };
            dh_core::sys::notify(t.tx("Ameaça encontrada", "Threat found"), &format!("{} ({detection}) {what}", path.file_name().unwrap_or_default().to_string_lossy()), true);
        };
        if !c.auto_quarantine {
            tell(false);
            return self.event("detected", vars);
        }
        match quarantine::add(path, engine, detection, hash) {
            Ok(_) => {
                tell(true);
                self.event("quarantined", vars);
            }
            // the antivirus or the person was faster
            Err(_) if missing(path) => self.event("gone", vars),
            // it changed since it was read: the new content is checked as a new file
            Err(e) if e == "other-file" => _ = lock(&self.pending).entry(path.into()).or_insert_with(|| Pending { size: 0, time: None, since: Instant::now(), checks: 0, manual: true }),
            Err(e) => {
                tell(false);
                self.event("detected", vars);
                *lock(&self.problem) = Some(Problem::File(path.display().to_string(), e, detection.into(), hash.into()));
            }
        }
    }

    /// Files whose size stopped changing: a download is only checked when it is complete.
    fn settled(&self, enabled: bool) -> Vec<(PathBuf, bool)> {
        let mut out = vec![];
        // looked at without the lock: the window adds files to it, and a disk may take long to answer
        let mut all = std::mem::take(&mut *lock(&self.pending));
        all.retain(|p, w| {
            if !enabled && !w.manual {
                return false;
            }
            let Some(m) = std::fs::metadata(p).ok().filter(|m| m.is_file()) else {
                if w.manual {
                    out.push((p.clone(), true)); // who asked for it hears that it could not be read
                }
                return false;
            };
            let now = (m.len(), m.modified().ok());
            if now != (w.size, w.time) {
                (w.size, w.time, w.since) = (now.0, now.1, Instant::now());
                return true;
            }
            if w.since.elapsed() < Duration::from_secs(if w.manual { 0 } else { 2 }) {
                return true;
            }
            if std::fs::File::open(p).is_err() && w.checks < 60 {
                w.checks += 1;
                w.since = Instant::now();
                return true;
            }
            out.push((p.clone(), w.manual));
            false
        });
        let mut now = lock(&self.pending);
        for (p, w) in all {
            now.entry(p).or_insert(w); // asked for again meanwhile: that one counts
        }
        out
    }
}

fn missing(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// What happens to each program, by name in lower case. The user's rules win over the built-in ones.
/// "Free memory now": all but what the automatic one never touches either.
pub fn free_now() -> memory::Trim {
    let c = ENGINE.config().optimizer;
    memory::trim(|n| spared(&c, n))
}
/// The same question for who frees memory elsewhere (optimizer, presets).
pub fn keeps_memory(name: &str) -> bool {
    spared(&ENGINE.config().optimizer, name)
}
fn spared(c: &Optimizer, name: &str) -> bool {
    pulse::delicate(name) || c.rules.iter().any(|r| r.action == "keep" && r.name.eq_ignore_ascii_case(name))
}

fn rules(c: &Optimizer) -> HashMap<String, String> {
    let mut m = HashMap::new();
    if c.smart {
        for n in ["compattelrunner", "devicecensus"] {
            m.insert(format!("{n}.exe"), "close".to_string());
        }
        for n in ["microsoftedgeupdate", "googleupdate", "adobearm", "jusched", "onedrive", "phoneexperiencehost", "widgets", "gamebarpresencewriter", "searchapp"] {
            m.insert(format!("{n}.exe"), "lower".to_string());
        }
    }
    m.extend(c.rules.iter().map(|r| (r.name.to_lowercase(), r.action.clone())));
    m
}

fn with_process<T>(pid: u32, f: impl FnOnce(HANDLE) -> Option<T>) -> Option<T> {
    unsafe {
        let h = th::OpenProcess(th::PROCESS_QUERY_LIMITED_INFORMATION | th::PROCESS_SET_INFORMATION, false, pid).ok()?;
        let r = f(h);
        let _ = CloseHandle(h);
        r
    }
}

/// How a program was before it was held back.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Was {
    class: th::PROCESS_CREATION_FLAGS,
    /// Only with a rule: the priority of its memory, and if Windows was already saving energy with it.
    memory: Option<(u32, bool)>,
}
struct Held {
    key: pulse::Key,
    was: Was,
    /// In lower case.
    name: String,
    /// By a rule, for as long as it is open; or only while the PC is short of processor.
    rule: bool,
}

/// This very process, and not another one that got its number.
fn same(h: HANDLE, start: i64) -> bool {
    let mut t = [windows::Win32::Foundation::FILETIME::default(); 4];
    let [a, b, c, d] = &mut t;
    unsafe { th::GetProcessTimes(h, a, b, c, d).is_ok() && (i64::from(t[0].dwHighDateTime) << 32 | i64::from(t[0].dwLowDateTime)) == start }
}
fn read<T: Default>(h: HANDLE, what: th::PROCESS_INFORMATION_CLASS, mut v: T) -> Option<T> {
    unsafe { th::GetProcessInformation(h, what, (&raw mut v).cast(), size_of::<T>() as u32).ok().map(|()| v) }
}
fn write<T>(h: HANDLE, what: th::PROCESS_INFORMATION_CLASS, v: T) {
    let _ = unsafe { th::SetProcessInformation(h, what, (&raw const v).cast(), size_of::<T>() as u32) };
}
/// Windows runs it where it spends the least energy; `None`: as Windows thinks best.
fn saver(h: HANDLE, on: bool) {
    let eco = th::PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    write(h, th::ProcessPowerThrottling, th::PROCESS_POWER_THROTTLING_STATE { Version: th::PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: if on { eco } else { 0 }, StateMask: if on { eco } else { 0 } });
}
fn memory_priority(h: HANDLE, p: u32) {
    write(h, th::ProcessMemoryPriority, th::MEMORY_PRIORITY_INFORMATION { MemoryPriority: th::MEMORY_PRIORITY(p) });
}

/// How it was, when it was lowered. `rule`: for good, so its memory goes first too, and it runs saving energy.
fn lower((pid, start): pulse::Key, rule: bool) -> Option<Was> {
    with_process(pid, |h| unsafe {
        let class = th::PROCESS_CREATION_FLAGS(th::GetPriorityClass(h));
        if class.0 == 0 || [th::BELOW_NORMAL_PRIORITY_CLASS, th::IDLE_PRIORITY_CLASS].contains(&class) || !same(h, start) {
            return None; // already there, or gone
        }
        th::SetPriorityClass(h, th::BELOW_NORMAL_PRIORITY_CLASS).ok()?;
        let memory = rule.then(|| read(h, th::ProcessMemoryPriority, th::MEMORY_PRIORITY_INFORMATION::default())).flatten().map(|m| {
            let s = read(h, th::ProcessPowerThrottling, th::PROCESS_POWER_THROTTLING_STATE { Version: th::PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() });
            memory_priority(h, m.MemoryPriority.0.min(2));
            saver(h, true);
            (m.MemoryPriority.0, s.is_some_and(|s| s.StateMask & th::PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0))
        });
        Some(Was { class, memory })
    })
}

fn restore_priority(l: &Held) {
    with_process(l.key.0, |h| unsafe {
        if !same(h, l.key.1) {
            return None;
        }
        // the user, or the program itself, chose another one meanwhile: that one stays
        if th::GetPriorityClass(h) == th::BELOW_NORMAL_PRIORITY_CLASS.0 {
            let _ = th::SetPriorityClass(h, l.was.class);
        }
        if let Some((p, saving)) = l.was.memory {
            memory_priority(h, p);
            saver(h, saving);
        }
        Some(())
    });
}

fn end((pid, start): pulse::Key) -> bool {
    unsafe {
        th::OpenProcess(th::PROCESS_QUERY_LIMITED_INFORMATION | th::PROCESS_TERMINATE, false, pid).is_ok_and(|h| {
            let ok = same(h, start) && th::TerminateProcess(h, 1).is_ok();
            let _ = CloseHandle(h);
            ok
        })
    }
}

/// Queues every file that appears or changes below a folder, until the generation moves on.
fn watch(e: &Engine, dir: &Path, generation: u64) -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_IO_PENDING, WAIT_OBJECT_0};
    use windows::Win32::Storage::FileSystem as fs;
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::core::HSTRING;
    let err = |e: windows::core::Error| e.message();
    unsafe {
        let h = fs::CreateFileW(&HSTRING::from(dir), fs::FILE_LIST_DIRECTORY.0, fs::FILE_SHARE_READ | fs::FILE_SHARE_WRITE | fs::FILE_SHARE_DELETE, None, fs::OPEN_EXISTING, fs::FILE_FLAG_BACKUP_SEMANTICS | fs::FILE_FLAG_OVERLAPPED, None).map_err(err)?;
        let ev = th::CreateEventW(None, true, false, None).map_err(err)?;
        let mut buf = vec![0u32; 16 << 10];
        let bytes = (buf.len() * 4) as u32;
        let r = loop {
            let mut o = OVERLAPPED { hEvent: ev, ..Default::default() };
            let what = fs::FILE_NOTIFY_CHANGE_FILE_NAME | fs::FILE_NOTIFY_CHANGE_SIZE | fs::FILE_NOTIFY_CHANGE_LAST_WRITE;
            if let Err(x) = fs::ReadDirectoryChangesW(h, buf.as_mut_ptr().cast(), bytes, true, what, None, Some(&mut o), None) {
                if x.code() != ERROR_IO_PENDING.to_hresult() {
                    break Err(x.message());
                }
            }
            lock(&e.problem).take_if(|p| matches!(p, Problem::Folder(f, _) if Path::new(f) == dir));
            while th::WaitForSingleObject(ev, 500) != WAIT_OBJECT_0 {
                if e.watch.load(Relaxed) != generation {
                    let _ = CancelIoEx(h, Some(&o)); // the buffer belongs to Windows until the wait below returns
                    break;
                }
            }
            let mut n = 0;
            let r = GetOverlappedResult(h, &o, &mut n, true);
            if e.watch.load(Relaxed) != generation {
                break Ok(());
            }
            if let Err(x) = r {
                break Err(x.message());
            }
            // n = 0: more changed at once than fits
            let names = if n == 0 { recent(dir) } else { changes(&buf, n as usize).into_iter().map(|p| dir.join(p)).collect() };
            let mut q = lock(&e.pending);
            for p in names.into_iter().filter(|p| worth_checking(p)) {
                q.entry(p).or_insert(Pending { size: 0, time: None, since: Instant::now(), checks: 0, manual: false });
            }
        };
        let _ = CloseHandle(ev);
        let _ = CloseHandle(h);
        r
    }
}

/// Names from the notification records: next offset, action, length in bytes, UTF-16 name.
fn changes(b: &[u32], len: usize) -> Vec<String> {
    let mut out = vec![];
    let mut at = 0usize;
    while at + 12 <= len.min(b.len() * 4) {
        let i = at / 4;
        let (next, action, n) = (b[i] as usize, b[i + 1], b[i + 2] as usize);
        if at + 12 + n > b.len() * 4 {
            break;
        }
        let name: Vec<u16> = (0..n / 2).map(|k| (b[i + 3 + k / 2] >> (16 * (k % 2))) as u16).collect();
        // 2 = removed, 4 = old name of a rename
        if action != 2 && action != 4 {
            out.push(String::from_utf16_lossy(&name));
        }
        if next == 0 {
            break;
        }
        at += next;
    }
    out
}

/// Files of the last minutes in the folder and one level below it.
fn recent(dir: &Path) -> Vec<PathBuf> {
    let mut l: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    let sub: Vec<PathBuf> = l.iter().filter(|p| p.is_dir()).flat_map(|p| std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path())).collect();
    l.extend(sub);
    l.retain(|p| p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(300))));
    l
}

/// Is Microsoft Defender's service running?
pub fn defender() -> Option<bool> {
    use windows::Win32::System::Services as sv;
    use windows::core::w;
    unsafe {
        let m = sv::OpenSCManagerW(None, None, sv::SC_MANAGER_CONNECT).ok()?;
        let r = match sv::OpenServiceW(m, w!("WinDefend"), sv::SERVICE_QUERY_STATUS) {
            Ok(s) => {
                let mut st = sv::SERVICE_STATUS::default();
                let r = sv::QueryServiceStatus(s, &mut st).ok().map(|()| st.dwCurrentState == sv::SERVICE_RUNNING);
                let _ = sv::CloseServiceHandle(s);
                r
            }
            // removed from this Windows
            Err(e) => (e.code() == windows::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST.to_hresult()).then_some(false),
        };
        let _ = sv::CloseServiceHandle(m);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn engine(c: Config) -> Arc<Engine> {
        Arc::new(Engine {
            config: Mutex::new(c), log: Mutex::default(), count: Counters::default(), pending: Mutex::default(), watch: AtomicU64::new(0), setup: AtomicBool::new(false), started: AtomicBool::new(false),
            problem: Mutex::default(), able: AtomicU8::new(0), lowered: Mutex::default(), ending: AtomicBool::new(false), want: AtomicU8::new(0), hand: OnceLock::new(), live: Mutex::default(),
        })
    }
    #[test]
    fn freeing_by_hand_respects_the_padlock() {
        let c = Optimizer { rules: vec![Rule { name: "Render.exe".into(), action: "keep".into() }, Rule { name: "slow.exe".into(), action: "lower".into() }], ..Default::default() };
        assert!(spared(&c, "render.EXE") && spared(&c, "Discord.exe") && !spared(&c, "slow.exe") && !spared(&c, "chrome.exe"));
    }
    #[test]
    fn only_new_trust_is_undone() {
        let mut p = Protection { allow_hashes: vec!["a".into()], ..Default::default() };
        p.trusted_names = [("a".to_string(), "x".to_string()), ("gone".to_string(), "y".to_string())].into();
        let c = Config { protection: p, ..Default::default() }.clean();
        assert_eq!(c.protection.trusted_names.len(), 1);
    }
    #[test]
    fn history_is_read_back_and_isolating_changes_it() {
        let e = engine(Config::default());
        e.event("detected", vec![("d", "X".into()), ("f", r"C:\a.exe".into())]);
        let l: VecDeque<Event> = serde_json::from_slice(&serde_json::to_vec(&*lock(&e.log)).unwrap()).unwrap();
        assert_eq!((l[0].kind.as_str(), l[0].vars[1].1.as_str()), ("detected", r"C:\a.exe"));
        let trouble = |f: &str| Problem::File(f.into(), "in use".into(), "X".into(), "0".repeat(64));
        *lock(&e.problem) = Some(trouble(r"C:\b.exe"));
        e.settle(r"C:\a.exe", "quarantined");
        assert_eq!(lock(&e.log)[0].kind, "quarantined");
        assert_eq!(*lock(&e.problem), Some(trouble(r"C:\b.exe")), "the other one is still there");
    }
    /// The antivirus or the person took it away: the warning and the word in the history go with it.
    #[test]
    fn a_threat_that_is_gone_is_not_a_warning_for_ever() {
        let e = engine(Config::default());
        let f = std::env::temp_dir().join(format!("dh-gone-{}.exe", std::process::id())).display().to_string();
        e.event("detected", vec![("d", "X".into()), ("f", f.clone())]);
        *lock(&e.problem) = Some(Problem::File(f.clone(), "in use".into(), "X".into(), String::new()));
        assert_eq!(e.isolate(&f, "X", ""), Err("gone".into()));
        assert!(lock(&e.log)[0].kind == "gone" && lock(&e.problem).is_none());
    }
    #[test]
    fn the_folders_of_the_person_are_known() {
        let l = personal();
        assert!(l.len() >= 5 && l.iter().all(|p| p.is_absolute()), "{l:?}");
        for p in &l {
            // as if TEMP pointed at one of them, or the tool for old files did
            assert!(downloads().is_some_and(|d| Path::new(&d) == p) || crate::pstools::cleaning_refused(p) == Some("system"), "{p:?}");
        }
    }
    #[test]
    fn it_only_guards_with_something_to_compare_and_somewhere_to_look() {
        let p = |enabled, folders: &[&str]| Protection { enabled, folders: folders.iter().map(|f| f.to_string()).collect(), ..Default::default() };
        assert_eq!(guard(&p(false, &["C:\\a"]), 9, true), Guard::Off);
        assert_eq!(guard(&p(true, &["C:\\a"]), 0, false), Guard::Blind);
        assert_eq!((guard(&p(true, &["C:\\a"]), 9, false), guard(&p(true, &["C:\\a"]), 0, true)), (Guard::On, Guard::On));
        assert_eq!(guard(&p(true, &[]), 9, false), Guard::Nowhere);
        assert!(usual_folders().iter().all(|f| Path::new(f).is_absolute()));
    }
    /// Beside a game this has to cost nothing. Nothing is changed: what acts on other programs is off, and only the looking is on.
    #[test]
    #[ignore = "by hand: forty seconds, prints numbers"]
    fn what_it_costs() {
        use windows::Win32::Foundation::FILETIME;
        let time = || {
            let mut t = [FILETIME::default(); 4];
            let [a, b, c, d] = &mut t;
            // SAFETY: this very process
            unsafe { th::GetProcessTimes(th::GetCurrentProcess(), a, b, c, d).unwrap() };
            [t[2], t[3]].iter().map(|t| (i64::from(t.dwHighDateTime) << 32 | i64::from(t.dwLowDateTime)) as f64 / 1e4).sum::<f64>()
        };
        let quiet = |enabled| Optimizer { enabled, smart: false, balance: false, memory: false, ..Default::default() };
        for (name, optimizer, files) in [("all off", quiet(false), false), ("optimizer looking", quiet(true), false), ("both", quiet(true), true)] {
            let folder = std::env::temp_dir().join(format!("dh-cost-{}", std::process::id())); // a folder of its own, empty
            std::fs::create_dir_all(&folder).unwrap();
            let folders = vec![folder.display().to_string()];
            let e = engine(Config { optimizer, protection: Protection { enabled: files, folders, ..Default::default() }, ..Default::default() });
            e.start(&Context::default());
            std::thread::sleep(Duration::from_secs(3));
            let from = time();
            std::thread::sleep(Duration::from_secs(10));
            println!("{name}: {:.2} ms of processor in each second", (time() - from) / 10.0);
            e.set(|c| (c.optimizer.enabled, c.protection.enabled) = (false, false));
            let _ = std::fs::remove_dir_all(folder);
        }
        // the page open: it looks every two seconds even with everything off
        let e = engine(Config::default());
        e.start(&Context::default());
        let from = time();
        (0..100).for_each(|_| {
            e.follow();
            std::thread::sleep(Duration::from_millis(100));
        });
        println!("page open: {:.2} ms of processor in each second", (time() - from) / 10.0);
        assert!(lock(&e.live).as_ref().is_some_and(|l| l.ram.0 > 0 && !l.heavy.is_empty() && l.cpu.is_some()), "the page has numbers");
    }
    /// While a disk answers slowly the window can still ask for more files.
    #[test]
    fn files_asked_for_again_are_not_lost() {
        let e = engine(Config::default());
        let f = std::env::temp_dir().join(format!("dh-settled-{}.bin", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        e.check(vec![f.clone(), "C:\\dh-does-not-exist.bin".into()]);
        assert_eq!(e.settled(false), [("C:\\dh-does-not-exist.bin".into(), true)], "first the size, then the file; what is gone is told at once");
        assert_eq!(e.settled(false), [(f.clone(), true)]);
        assert!(e.settled(false).is_empty() && lock(&e.pending).is_empty());
        std::fs::remove_file(f).unwrap();
    }
    #[test]
    fn one_switch_for_both_brings_back_what_was_on() {
        let e = engine(Config { protection: Protection { enabled: true, folders: vec!["C:\\a".into()], ..Default::default() }, ..Default::default() });
        assert_eq!(e.guard(), None, "nobody looked yet");
        e.able.store(1, Relaxed);
        assert_eq!(e.guard(), Some(Guard::Blind));
        // only the optimizer was on: turning on again downloads nothing
        for (files, optimizer) in [(false, true), (true, false), (true, true)] {
            let mut c = Config::default();
            (c.protection.enabled, c.optimizer.enabled) = (files, optimizer);
            assert!(!c.turn_all(false) && !c.protection.enabled && !c.optimizer.enabled);
            assert_eq!((c.turn_all(true), c.optimizer.enabled), (files, optimizer));
        }
        assert!(Config::default().turn_all(true), "nothing was on before: the check of files");
    }
    #[test]
    fn a_folder_that_is_gone_is_said() {
        let e = engine(Config::default());
        assert!(watch(&e, Path::new("C:\\dh-does-not-exist"), 0).is_err());
    }
    #[test]
    fn import_keeps_choices_but_starts_nothing() {
        let c = import(br#"{"optimizer":{"enabled":true,"cooldownMin":7},"protection":{"enabled":true,"clamav":true}}"#);
        assert!(!c.optimizer.enabled && !c.protection.enabled && c.optimizer.cooldown_min == 7 && c.protection.clamav);
        assert!(!import(b"broken").optimizer.enabled);
    }
    #[test]
    fn settings_from_anywhere_become_safe() {
        let c: Config = serde_json::from_str(r#"{"optimizer":{"enabled":true,"memoryThresholdPct":99,"cooldownMin":0,"rules":[{"name":"lsass.exe","action":"close"},{"name":"OneDrive","action":"lower"},{"name":"onedrive.exe","action":"close"},{"name":"a\\b.exe","action":"close"},{"name":"x.exe","action":"run"}]},"protection":{"folders":["..\\x","C:\\Users"],"maxFileMb":1},"other":1}"#).unwrap();
        let c = c.clean();
        assert_eq!((c.optimizer.memory_threshold_pct, c.optimizer.cooldown_min, c.protection.max_file_mb), (40, 2, 10));
        assert_eq!(c.optimizer.rules, [Rule { name: "OneDrive.exe".into(), action: "lower".into() }]);
        assert_eq!(c.protection.folders, ["C:\\Users"]);
        assert!(rule_name("DarkHub Suite.exe").is_none() && rule_name("explorer").is_none() && rule_name("").is_none());
        // options that were being typed do not undo the switch
        let mut now = Config { optimizer: Optimizer { enabled: false, ..c.optimizer.clone() }, ..Default::default() };
        now.options(Optimizer { enabled: true, min_process_mb: 300, ..Default::default() });
        assert!(!now.optimizer.enabled && now.optimizer.min_process_mb == 300);
        let mut o = c.optimizer;
        o.rules = vec![Rule { name: "Widgets.exe".into(), action: "close".into() }];
        let r = rules(&o);
        assert_eq!((r["widgets.exe"].as_str(), r["onedrive.exe"].as_str()), ("close", "lower"));
    }
    #[test]
    fn names_from_windows_records() {
        let mut b: Vec<u32> = vec![20, 1, 6, 0x0062_0061, 0x0063, 0, 2, 2, 0x0078];
        assert_eq!(changes(&b, 36), ["abc"]);
        b[6] = 3;
        assert_eq!(changes(&b, 36), ["abc", "x"]);
        assert!(changes(&[0, 1, 9999], 12).is_empty());
    }
    #[test]
    fn a_folder_is_watched_and_a_finished_file_is_seen_once() {
        let d = std::env::temp_dir().join(format!("dh-watch-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let e = engine(Config::default());
        let (e2, d2) = (e.clone(), d.clone());
        let t = std::thread::spawn(move || watch(&e2, &d2, 0));
        std::thread::sleep(Duration::from_millis(500));
        std::fs::write(d.join("sub").join("a.exe"), "hello").unwrap();
        std::fs::write(d.join("b.part"), "hello").unwrap();
        let end = Instant::now() + Duration::from_secs(12);
        let mut got = vec![];
        while got.is_empty() && Instant::now() < end {
            got = e.settled(true);
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(got, [(d.join("sub").join("a.exe"), false)]);
        e.watch.store(1, Relaxed);
        t.join().unwrap().unwrap();
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn priority_goes_down_and_comes_back() {
        let mut c = std::os::windows::process::CommandExt::creation_flags(&mut std::process::Command::new(r"C:\Windows\System32\PING.EXE"), th::NORMAL_PRIORITY_CLASS.0).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let l = pulse::look(&mut vec![]).unwrap();
        let key = l.procs.iter().find(|p| p.pid == c.id()).unwrap().key();
        let e = engine(Config::default());
        let now = || with_process(key.0, |h| Some((unsafe { th::GetPriorityClass(h) }, read(h, th::ProcessMemoryPriority, th::MEMORY_PRIORITY_INFORMATION::default())?.MemoryPriority.0))).unwrap();
        let before = now();
        for rule in [false, true] {
            assert!(e.hold(key, "ping.exe", rule) && !e.hold(key, "ping.exe", rule), "once is enough");
            assert_eq!(now(), (th::BELOW_NORMAL_PRIORITY_CLASS.0, if rule { 2 } else { before.1 }));
            assert_eq!(e.release(|h| h.rule == rule), [key]);
            assert_eq!(now(), before);
        }
        // another process that got the same number is not touched
        assert!(lower((key.0, key.1 + 1), false).is_none() && !end((key.0, key.1 + 1)));
        // a choice of the user meanwhile stays
        assert!(e.hold(key, "ping.exe", false));
        with_process(key.0, |h| unsafe { th::SetPriorityClass(h, th::IDLE_PRIORITY_CLASS).ok() });
        e.give_back();
        assert_eq!(now().0, th::IDLE_PRIORITY_CLASS.0);
        with_process(key.0, |h| unsafe { th::SetPriorityClass(h, th::NORMAL_PRIORITY_CLASS).ok() });
        e.end();
        assert!(!e.hold(key, "ping.exe", true), "nothing is left behind when DarkHub closes");
        c.kill().unwrap();
        c.wait().unwrap();
    }
}
