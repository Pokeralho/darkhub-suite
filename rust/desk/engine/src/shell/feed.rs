//! What the widgets say, read on threads of their own and only what is being shown: the machine, the network ports of who
//! codes, repositories, games of the library of DarkHub, music with its sound and its words.
use super::kit::PAST;
use super::{Lang, tx};
use crate::{Home, ear, win};
use desk_model::files;
use desk_model::games::{Games, PICTURES, Pictures};
use desk_model::shell::lyrics;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Media::Control::*;
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
use windows::core::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Machine {
    pub cpu: f32,
    pub ram: f32,
    pub gpu: Option<Card>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub name: String,
    pub busy: f32,
    /// Bytes, used and all of it.
    pub memory: (u64, u64),
    pub heat: Option<u32>,
    pub fan: Option<u32>,
    pub power: Option<u32>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Repo {
    pub dir: PathBuf,
    pub name: String,
    pub branch: String,
    /// `None`: there is no git on this PC to count them.
    pub changed: Option<usize>,
    pub ahead: usize,
    pub behind: usize,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Game {
    /// In the library.
    pub id: String,
    pub name: String,
    /// Files of this PC, seen to be there when they were read. Empty: none.
    pub cover: PathBuf,
    /// A picture, an `.ico` or the program: for a game without a cover.
    pub icon: PathBuf,
    /// What opens it, and its arguments.
    pub open: (String, String),
    pub last: i64,
}
impl Game {
    /// The names of its two pictures among the pictures of the desktop: by file, so that no game shows that of another.
    pub fn keys(&self) -> [String; 2] {
        [format!("game:{}", self.cover.display()), format!("icon:{}", self.icon.display())]
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Played {
    pub name: String,
    pub start: i64,
    pub seconds: u64,
    /// Of the last seven days.
    pub week: u64,
}
#[derive(Clone, Debug, Default)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Seconds, and when they were so.
    pub at: f32,
    pub since: Option<Instant>,
    pub long: f32,
    pub words: Vec<(f32, String)>,
}
impl Song {
    pub fn now(&self) -> f32 {
        let on = self.since.filter(|_| self.playing).map_or(0.0, |s| s.elapsed().as_secs_f32());
        if self.long > 0.0 { (self.at + on).min(self.long) } else { self.at + on }
    }
    pub fn id(&self) -> String {
        format!("{}\n{}", self.artist, self.title)
    }
}
#[derive(Default)]
pub struct News {
    pub machine: Machine,
    pub ports: Vec<(String, u16)>,
    pub repos: Vec<Repo>,
    /// The last played, for the menus.
    pub games: Vec<Game>,
    /// What the widget of games shows, as the person chose: a pinned one may have been played long ago. Of the first choice.
    pub picks: Vec<Game>,
    /// The same for each widget of games, by its choice.
    pub shelves: Vec<(Games, Vec<Game>)>,
    /// The last readings of processor, card and memory, the newest at the end.
    pub past: [Vec<f32>; 3],
    pub played: Option<Played>,
    pub song: Option<Song>,
    /// The picture of the song, still packed, until it is put on the card.
    pub cover: Option<Vec<u8>>,
    pub sound: Vec<f32>,
    /// The way out to the network (`view::Pc::net`), and if there is something in the recycle bin.
    pub pc: (u8, bool),
}
impl News {
    fn every(&self) -> impl Iterator<Item = &Game> {
        self.games.iter().chain(&self.picks).chain(self.shelves.iter().flat_map(|s| &s.1))
    }
    /// Every game that some widget or menu shows, once, for its picture.
    pub fn faces(&self) -> impl Iterator<Item = &Game> {
        let mut seen = HashSet::new();
        self.every().filter(move |g| seen.insert((g.id.as_str(), g.name.as_str(), g.cover.as_path())))
    }
    /// A game that was on the screen, in a widget or in a menu.
    pub fn game(&self, id: &str) -> Option<&Game> {
        self.every().find(|g| g.id == id)
    }
    /// What a widget of games with this choice shows. Until it is read for it, what the first one shows.
    pub fn picks_of(&self, choice: &Games) -> &[Game] {
        self.shelves.iter().find(|s| s.0 == *choice).map_or(&self.picks, |s| &s.1)
    }
    /// Keeps what was just read for the graphs.
    pub fn remember(&mut self) {
        let m = &self.machine;
        // the first reading of the processor has nothing to be compared with and says zero
        let cpu = (m.cpu > 0.0 || !self.past[0].is_empty()).then_some(m.cpu);
        let now = [cpu, m.gpu.as_ref().map(|g| g.busy), Some(m.ram)];
        for (l, v) in self.past.iter_mut().zip(now) {
            l.extend(v);
            let over = l.len().saturating_sub(PAST);
            l.drain(..over);
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Press {
    Back,
    Toggle,
    Next,
}
/// What is on the screen now, and what is not worth reading.
#[derive(Default)]
struct Wanted {
    all: Mutex<HashSet<String>>,
    still: AtomicBool,
    sound: AtomicBool,
    lyrics: AtomicBool,
    /// The choices of the widgets of games, with their counts already decided.
    games: Mutex<Vec<Games>>,
}
pub struct Feed {
    news: Arc<Mutex<News>>,
    wanted: Arc<Wanted>,
    player: Sender<Press>,
}
fn lock(n: &Mutex<News>) -> MutexGuard<'_, News> {
    n.lock().unwrap_or_else(|e| e.into_inner())
}

impl Feed {
    /// `told`: something is new.
    pub fn start(home: &Home, told: impl Fn() + Send + Clone + 'static) -> Self {
        let (news, wanted) = (Arc::new(Mutex::new(News::default())), Arc::new(Wanted::default()));
        let (player, pressed) = channel();
        let c = home.config();
        let (n, w, t, data) = (news.clone(), wanted.clone(), told.clone(), home.data.clone());
        std::thread::spawn(move || slow(&n, &w, &t, &data, &c.projects));
        let (n, w, t, dir) = (news.clone(), wanted.clone(), told, home.dir().join("lyrics"));
        std::thread::spawn(move || music(&n, &w, &t, &pressed, &dir));
        let (n, w) = (news.clone(), wanted.clone());
        std::thread::spawn(move || ear::listen(48, || w.sound.load(Relaxed) && !w.still.load(Relaxed), |b| lock(&n).sound = b.to_vec()));
        Self { news, wanted, player }
    }
    pub fn news(&self) -> MutexGuard<'_, News> {
        lock(&self.news)
    }
    pub fn want(&self, names: impl Iterator<Item = String>, lyrics: bool, games: Vec<Games>) {
        let mut all: Vec<Games> = vec![];
        for g in games {
            if !all.contains(&g) {
                all.push(g);
            }
        }
        *self.wanted.games.lock().unwrap_or_else(|e| e.into_inner()) = all;
        *self.wanted.all.lock().unwrap_or_else(|e| e.into_inner()) = names.collect();
        self.wanted.lyrics.store(lyrics, Relaxed);
    }
    /// Nobody sees the widgets, or a game is open.
    pub fn rest(&self, still: bool) {
        self.wanted.still.store(still, Relaxed);
    }
    pub fn listen(&self, on: bool) {
        self.wanted.sound.store(on, Relaxed);
    }
    pub fn press(&self, p: Press) {
        let _ = self.player.send(p);
    }
}

fn slow(news: &Mutex<News>, w: &Wanted, told: &impl Fn(), data: &Path, projects: &[PathBuf]) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut m = Meter::default();
    let mut next: HashMap<&str, Instant> = HashMap::new();
    // what was read last: the times of the two files, and the choices it was read for
    let (mut library, mut found): (Option<([Option<SystemTime>; 2], Vec<Games>)>, Vec<PathBuf>) = (None, vec![]);
    let mut walked = None::<Instant>;
    loop {
        if !w.still.load(Relaxed) {
            let want = w.all.lock().map(|w| w.clone()).unwrap_or_default();
            let has = |l: &[&str]| l.iter().any(|n| want.contains(*n));
            let mut due = |name: &'static str, secs: u64| {
                let t = Instant::now();
                let yes = next.get(name).is_none_or(|n| *n <= t);
                if yes {
                    next.insert(name, t + Duration::from_secs(secs));
                }
                yes
            };
            let mut new = false;
            if due("pc", 5) {
                let x = pc();
                let mut n = lock(news);
                new |= n.pc != x;
                n.pc = x;
            }
            if has(&["machine", "gpu"]) && due("machine", 2) {
                let x = m.read();
                let mut n = lock(news);
                new |= n.machine != x;
                n.machine = x;
                let was = n.past.clone();
                n.remember();
                new |= n.past != was;
            }
            if has(&["ports"]) && due("ports", 4) {
                let x = ports();
                let mut n = lock(news);
                new |= n.ports != x;
                n.ports = x;
            }
            if has(&["library", "last-session"]) {
                let choices = w.games.lock().unwrap_or_else(|e| e.into_inner()).clone();
                // a choice made on the page is seen at once, also when no file changed
                if due("library", 5) || library.as_ref().is_some_and(|l| l.1 != choices) {
                    let at = (["library.json", PICTURES].map(|f| std::fs::metadata(data.join(f)).and_then(|m| m.modified()).ok()), choices);
                    if at.0[0].is_some() && Some(&at) != library.as_ref() && let Some((g, shelves, p)) = read(data, now(), &at.1) {
                        let mut n = lock(news);
                        n.picks = shelves.first().cloned().unwrap_or_default();
                        n.shelves = at.1.iter().cloned().zip(shelves).collect();
                        (n.games, n.played, new) = (g, p, true);
                        library = Some(at);
                    }
                }
            }
            if has(&["repos"]) && due("repos", 45) {
                // looking for folders is the slow part, and they do not come every minute
                if walked.is_none_or(|t| t.elapsed().as_secs() > 1800) {
                    walked = Some(Instant::now());
                    found = repositories(projects);
                }
                found.sort_by_key(|d| std::cmp::Reverse(touched(d)));
                // as many as the widget may be asked for
                let x: Vec<Repo> = found.iter().take(6).map(|d| repo(d)).collect();
                let mut n = lock(news);
                new |= n.repos != x;
                n.repos = x;
            }
            if new {
                told();
            }
        }
        std::thread::sleep(Duration::from_millis(if w.still.load(Relaxed) { 1500 } else { 500 }));
    }
}
/// Asked here and not where the bars are drawn: with a disk that sleeps, the recycle bin takes seconds to answer.
fn pc() -> (u8, bool) {
    unsafe {
        let mut n = 0;
        // no address is called: Windows only says by which way it would go
        let net = if GetBestInterface(0x0808_0808, &mut n) == 0 {
            let mut r = MIB_IF_ROW2 { InterfaceIndex: n, ..Default::default() };
            if GetIfEntry2(&mut r).is_ok() && r.Type == 71 { 2 } else { 1 }
        } else {
            0
        };
        let mut b = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        (net, SHQueryRecycleBinW(None, &mut b).is_ok() && b.i64NumItems > 0)
    }
}
pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Processor, memory and card, by the counters of Windows: the same numbers as the Task Manager, of any maker.
#[derive(Default)]
struct Meter {
    before: Option<(u64, u64)>,
    query: Option<(PDH_HQUERY, PDH_HCOUNTER, PDH_HCOUNTER)>,
    card: Option<(String, u64, u32)>,
    looked: bool,
}
impl Meter {
    fn read(&mut self) -> Machine {
        let n = |f: FILETIME| u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime);
        let mut m = Machine::default();
        unsafe {
            let (mut idle, mut k, mut u) = Default::default();
            if GetSystemTimes(Some(&mut idle), Some(&mut k), Some(&mut u)).is_ok() {
                let x = (n(idle), n(k) + n(u)); // the time of the kernel already has the idle one in it
                if let Some(b) = self.before && x.1 > b.1 {
                    m.cpu = (1.0 - x.0.saturating_sub(b.0) as f32 / (x.1 - b.1) as f32).clamp(0.0, 1.0);
                }
                self.before = Some(x);
            }
            let mut s = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut s).is_ok() {
                m.ram = s.dwMemoryLoad as f32 / 100.0;
            }
        }
        m.gpu = self.gpu();
        m
    }
    fn gpu(&mut self) -> Option<Card> {
        unsafe {
            if !std::mem::replace(&mut self.looked, true) {
                self.card = card();
                let (mut q, mut a, mut b) = Default::default();
                if PdhOpenQueryW(None, 0, &mut q) == 0 && PdhAddEnglishCounterW(q, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut a) == 0 && PdhAddEnglishCounterW(q, w!(r"\GPU Adapter Memory(*)\Dedicated Usage"), 0, &mut b) == 0 {
                    self.query = Some((q, a, b));
                    PdhCollectQueryData(q);
                }
            }
            let (name, all, adapter) = self.card.clone()?;
            let (q, busy, memory) = self.query?;
            if PdhCollectQueryData(q) != 0 {
                return None;
            }
            // the busiest kind of engine is what the Task Manager shows
            let mut kinds: HashMap<String, f64> = HashMap::new();
            for (n, v) in list(busy) {
                if let Some(x) = n.find("_luid_") {
                    *kinds.entry(n[x..].into()).or_default() += v;
                }
            }
            let used = list(memory).into_iter().map(|x| x.1 as u64).max().unwrap_or(0);
            let mut c = Card { name, busy: (kinds.values().fold(0.0, |a: f64, b| a.max(*b)) / 100.0).min(1.0) as f32, memory: (used, all), ..Default::default() };
            let mut p = D3DKMT_ADAPTER_PERFDATA::default();
            let mut i = D3DKMT_QUERYADAPTERINFO { hAdapter: adapter, Type: KMTQAITYPE_ADAPTERPERFDATA, pPrivateDriverData: (&raw mut p).cast(), PrivateDriverDataSize: size_of_val(&p) as u32 };
            if adapter != 0 && D3DKMTQueryAdapterInfo(&mut i).is_ok() {
                // a driver that does not know says zero
                c.heat = Some(p.Temperature / 10).filter(|t| (1..150).contains(t));
                c.fan = Some(p.FanRPM).filter(|f| (1..20_000).contains(f));
                c.power = Some(p.Power / 10).filter(|f| (1..200).contains(f));
            }
            Some(c)
        }
    }
}
unsafe fn list(c: PDH_HCOUNTER) -> Vec<(String, f64)> {
    unsafe {
        let (mut size, mut n) = (0, 0);
        PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut n, None);
        let mut b: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = vec![Default::default(); size as usize / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() + 1];
        if size == 0 || PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut n, Some(b.as_mut_ptr())) != 0 {
            return vec![];
        }
        b[..n as usize].iter().filter(|i| i.FmtValue.CStatus == 0).map(|i| (i.szName.to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue)).collect()
    }
}
/// The card with the most memory of its own: its name, that memory and its handle.
fn card() -> Option<(String, u64, u32)> {
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let d = (0..).map_while(|n| f.EnumAdapters1(n).ok()).filter_map(|a| a.GetDesc1().ok()).filter(|d| d.VendorId != 0x1414).max_by_key(|d| d.DedicatedVideoMemory)?;
        let name = String::from_utf16_lossy(&d.Description).trim_end_matches('\0').replace("(R)", "").replace("(TM)", "");
        let mut o = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: d.AdapterLuid, hAdapter: 0 };
        let _ = D3DKMTOpenAdapterFromLuid(&mut o);
        Some((name.trim_start_matches("NVIDIA ").trim_start_matches("AMD ").trim().into(), d.DedicatedVideoMemory as u64, o.hAdapter))
    }
}

const DEV: [&str; 22] = ["node", "bun", "deno", "python", "pythonw", "java", "javaw", "dotnet", "postgres", "mysqld", "mariadbd", "mongod", "redis-server", "nginx", "httpd", "php", "ruby", "com.docker.backend", "wslrelay", "vite", "caddy", "iisexpress"];
/// Who waits for connections on this PC: the tools of who codes, and what was made by who uses it. Windows and what was
/// installed (OneDrive, Steam, Discord) are left out.
fn ports() -> Vec<(String, u16)> {
    let mut l: BTreeMap<u16, u32> = BTreeMap::new();
    for (family, step, port, pid) in [(2u32, 24usize, 8usize, 20usize), (23, 56, 20, 52)] {
        let mut size = 0;
        unsafe { GetExtendedTcpTable(None, &mut size, false, family, TCP_TABLE_OWNER_PID_LISTENER, 0) };
        let mut b = vec![0u32; size as usize / 4 + 64];
        size = b.len() as u32 * 4;
        if unsafe { GetExtendedTcpTable(Some(b.as_mut_ptr().cast()), &mut size, false, family, TCP_TABLE_OWNER_PID_LISTENER, 0) } != 0 {
            continue;
        }
        for r in b[1..].chunks_exact(step / 4).take(b[0] as usize) {
            l.entry(u16::from_be(r[port / 4] as u16)).or_insert(r[pid / 4]);
        }
    }
    let installed: Vec<String> = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "LOCALAPPDATA", "APPDATA"].iter().filter_map(|v| Some(std::env::var(v).ok()?.to_lowercase() + "\\")).collect();
    let mut names: HashMap<u32, Option<String>> = HashMap::new();
    let mut l: Vec<(bool, String, u16)> = l.into_iter().filter(|x| x.0 < 49152).filter_map(|(port, pid)| {
        let name = names.entry(pid).or_insert_with(|| {
            let e = win::program_of(pid)?;
            let name = Path::new(&e).file_stem()?.to_string_lossy().into_owned();
            (DEV.contains(&name.to_lowercase().as_str()) || !installed.iter().any(|d| e.to_lowercase().starts_with(d))).then_some(name)
        }).clone()?;
        Some((!DEV.contains(&name.to_lowercase().as_str()), name, port))
    }).collect();
    l.sort();
    l.truncate(10); // the most that the widget may be asked for
    l.into_iter().map(|(_, n, p)| (if n == "com.docker.backend" { "docker".into() } else { n }, p)).collect()
}

/// Folders with a `.git`, up to three below the usual places of projects.
fn repositories(own: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = own.to_vec();
    if roots.is_empty() {
        let names = ["source\\repos", "Projects", "Projetos", "projects", "dev", "code", "git", "repos", "Workspace", "Documents\\GitHub", "Desktop"];
        if let Some(h) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            roots.extend(names.iter().map(|n| h.join(n)));
        }
        for d in ["C", "D", "E", "F"] {
            roots.extend(["Projects", "Projetos", "dev", "code", "git", "repos", "Workspace"].iter().map(|n| PathBuf::from(format!(r"{d}:\{n}"))));
        }
    }
    let mut seen = HashSet::new();
    let mut all = vec![];
    let from = Instant::now();
    // the near ones first: a big folder does not take the time of the others
    let mut next: VecDeque<(PathBuf, u32)> = roots.into_iter().filter(|r| r.is_dir()).map(|r| (r, 0)).collect();
    while let Some((d, deep)) = next.pop_front() {
        if from.elapsed().as_secs() > 4 || !seen.insert(d.to_string_lossy().to_lowercase()) {
            continue;
        }
        if d.join(".git").exists() {
            all.push(d);
        } else if deep < 3 {
            let skip = |n: &str| n.starts_with(['.', '$', '_']) || ["node_modules", "target", "dist", "build", "AppData"].contains(&n);
            next.extend(std::fs::read_dir(&d).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !skip(&e.file_name().to_string_lossy())).take(200).map(|e| (e.path(), deep + 1)));
        }
    }
    all
}
fn git_dir(d: &Path) -> PathBuf {
    let g = d.join(".git");
    // a work tree or a submodule only says where it is
    std::fs::read_to_string(&g).ok().and_then(|t| Some(d.join(t.strip_prefix("gitdir:")?.trim()))).unwrap_or(g)
}
fn touched(d: &Path) -> Option<SystemTime> {
    let g = git_dir(d);
    ["index", "HEAD", "logs/HEAD"].iter().filter_map(|n| std::fs::metadata(g.join(n)).ok()?.modified().ok()).max()
}
fn repo(d: &Path) -> Repo {
    let head = std::fs::read_to_string(git_dir(d).join("HEAD")).unwrap_or_default();
    let head = head.trim();
    let mut r = Repo { dir: d.into(), name: d.file_name().unwrap_or_default().to_string_lossy().into_owned(), branch: head.strip_prefix("ref: refs/heads/").unwrap_or(head.get(..7).unwrap_or(head)).into(), ..Default::default() };
    // a repository can name programs to run at `status`: none of them runs from here
    let out = std::process::Command::new("git").arg("-C").arg(d).args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=NUL", "status", "--porcelain=v2", "--branch", "--ignore-submodules=all"]).creation_flags((CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS).0).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
    if let Ok(o) = out && o.status.success() {
        let t = String::from_utf8_lossy(&o.stdout);
        r.changed = Some(t.lines().filter(|l| !l.starts_with('#')).count());
        if let Some((a, b)) = t.lines().find_map(|l| l.strip_prefix("# branch.ab +")).and_then(|l| l.split_once(" -")) {
            (r.ahead, r.behind) = (a.parse().unwrap_or(0), b.parse().unwrap_or(0));
        }
    }
    r
}

/// The last played, what each choice shows and the last session.
type Read = (Vec<Game>, Vec<Vec<Game>>, Option<Played>);
/// The library and the pictures that DarkHub found, as they are on the disk now. Without the pictures the games still come.
fn read(data: &Path, now: i64, choices: &[Games]) -> Option<Read> {
    let v = files::load::<serde_json::Value>(&data.join("library.json"))?;
    Some(shelves(&v, &files::load(&data.join(PICTURES)).unwrap_or_default(), choices, now))
}
/// The same for one choice.
pub fn shelf(data: &Path, now: i64, choice: &Games) -> Option<(Vec<Game>, Vec<Game>, Option<Played>)> {
    let (recent, mut picks, played) = read(data, now, std::slice::from_ref(choice))?;
    Some((recent, picks.pop().unwrap_or_default(), played))
}
#[cfg(test)]
fn games(v: &serde_json::Value, pictures: &Pictures, choice: &Games, now: i64) -> (Vec<Game>, Vec<Game>, Option<Played>) {
    let (recent, mut picks, played) = shelves(v, pictures, std::slice::from_ref(choice), now);
    (recent, picks.pop().unwrap_or_default(), played)
}
/// The library that DarkHub keeps, only read here.
fn shelves(v: &serde_json::Value, pictures: &Pictures, choices: &[Games], now: i64) -> Read {
    let empty = vec![];
    let all = v["games"].as_array().unwrap_or(&empty);
    let s = |g: &serde_json::Value, k: &str| g[k].as_str().unwrap_or_default().to_string();
    let mut l: Vec<(Game, &serde_json::Value)> = all.iter().filter(|g| g["hidden"] != true && g["shop"]["gone"] != true).map(|g| {
        let (exe, store, id) = (s(g, "exePath"), s(g, "store"), s(g, "storeId"));
        let steam = store == "Steam" && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
        (Game {
            id: s(g, "id"),
            name: s(g, "name"),
            open: if steam { (format!("steam://rungameid/{id}"), String::new()) } else { (exe, s(g, "args")) },
            last: g["lastPlayedAt"].as_i64().unwrap_or(0).max(g["shop"]["last"].as_i64().unwrap_or(0)),
            ..Default::default()
        }, g)
    }).filter(|g| !g.0.open.0.is_empty()).collect();
    l.sort_by_key(|g| std::cmp::Reverse(g.0.last));
    // the disk is asked only for the ones that are shown, and here: never while something is drawn
    let there = |p: &str| Path::new(p).is_file().then(|| PathBuf::from(p));
    let shown = |(game, g): &(Game, &serde_json::Value)| {
        let mut game = game.clone();
        let found = pictures.games.get(&game.id);
        game.cover = found.and_then(|p| there(&p.cover)).or_else(|| there(&s(g, "coverPath"))).unwrap_or_default();
        game.icon = found.and_then(|p| there(&p.icon)).or_else(|| there(g["shop"]["icon"].as_str().unwrap_or_default())).unwrap_or_else(|| s(g, "exePath").into());
        game
    };
    // chosen among all of them, before the list of the menus is cut: a pinned one may be far down
    let picks = choices.iter().map(|c| c.pick(&l, |x| x.0.id.as_str(), 4).into_iter().map(&shown).collect()).collect();
    let recent = l.iter().take(8).map(&shown).collect();
    let sessions = v["sessions"].as_array().unwrap_or(&empty);
    let last = sessions.iter().max_by_key(|s| s["start"].as_i64());
    let played = last.and_then(|x| {
        let name = all.iter().find(|g| g["id"] == x["game"]).map(|g| s(g, "name"))?;
        let week = sessions.iter().filter(|s| s["start"].as_i64().is_some_and(|t| now - t < 7 * 86_400_000)).filter_map(|s| s["seconds"].as_u64()).sum();
        Some(Played { name, start: x["start"].as_i64()?, seconds: x["seconds"].as_u64()?, week })
    });
    (recent, picks, played)
}
/// `3 h 20 min`.
pub fn time(secs: u64) -> String {
    let m = secs / 60;
    if m >= 60 { format!("{} h {:02} min", m / 60, m % 60) } else { format!("{} min", m.max(1)) }
}
pub fn ago(ms: i64, lang: Lang) -> String {
    let d = ms.max(0) / 86_400_000;
    let h = ms.max(0) / 3_600_000;
    match (d, h) {
        (0, 0) => tx(lang, "agora há pouco", "just now").into(),
        (0, h) => tx(lang, "há {n} h", "{n} h ago").replace("{n}", &h.to_string()),
        (1, _) => tx(lang, "ontem", "yesterday").into(),
        (d, _) => tx(lang, "há {n} dias", "{n} days ago").replace("{n}", &d.to_string()),
    }
}

/// Any player that speaks to Windows: Spotify, a browser, RizeTune.
fn music(news: &Arc<Mutex<News>>, w: &Wanted, told: &(impl Fn() + Clone + Send + 'static), pressed: &Receiver<Press>, keep: &Path) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut m = None;
    let (mut shown, mut asked) = (String::new(), String::new());
    loop {
        // at the start of Windows its service may come after us
        if m.is_none() {
            m = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|r| r.join()).ok();
        }
        let press = pressed.recv_timeout(Duration::from_millis(1000));
        if matches!(press, Err(std::sync::mpsc::RecvTimeoutError::Disconnected)) {
            return;
        }
        if w.still.load(Relaxed) && press.is_err() {
            continue;
        }
        let s = match m.as_ref().map(|m| m.GetCurrentSession()) {
            Some(Ok(s)) => Some(s),
            // nobody plays is told as an error that says that all went well; any other is of a service that ended
            Some(Err(e)) => {
                m = m.filter(|_| e.code().is_ok());
                None
            }
            None => None,
        };
        if let (Ok(p), Some(s)) = (press, &s) {
            let _ = match p {
                Press::Back => s.TrySkipPreviousAsync(),
                Press::Toggle => s.TryTogglePlayPauseAsync(),
                Press::Next => s.TrySkipNextAsync(),
            }.and_then(|r| r.join());
            std::thread::sleep(Duration::from_millis(120));
        }
        let song = s.as_ref().and_then(|s| song(s).ok()).filter(|s| !s.title.is_empty());
        let Some(mut song) = song else {
            shown.clear();
            if lock(news).song.take().is_some() {
                told();
            }
            continue;
        };
        let id = song.id();
        if id != shown {
            shown.clone_from(&id);
            let c = s.as_ref().and_then(|s| cover(s).ok());
            let mut n = lock(news);
            n.cover = Some(c.unwrap_or_default());
        } else if let Some(old) = &lock(news).song {
            song.words.clone_from(&old.words);
        }
        // where it is goes on by itself: only a jump is news
        let old = lock(news).song.replace(song.clone());
        if old.is_none_or(|o| o.id() != id || o.playing != song.playing || (o.now() - song.now()).abs() > 1.5) {
            told();
        }
        if w.lyrics.load(Relaxed) && asked != id {
            asked.clone_from(&id);
            // apart: a network that does not answer would hold the buttons of the player
            let (news, told, keep) = (news.clone(), told.clone(), keep.to_path_buf());
            std::thread::spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let l = words(&song, &keep);
                if let Some(s) = &mut lock(&news).song && s.id() == id {
                    s.words = l;
                }
                told();
            });
        } else if !w.lyrics.load(Relaxed) && !asked.is_empty() {
            asked.clear();
            if let Some(s) = &mut lock(news).song {
                s.words.clear();
            }
            told();
        }
    }
}
fn song(s: &GlobalSystemMediaTransportControlsSession) -> Result<Song> {
    let p = s.TryGetMediaPropertiesAsync()?.join()?;
    let t = s.GetTimelineProperties()?;
    let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    let secs = |t: windows::Foundation::TimeSpan| t.Duration as f32 / 1e7;
    // the player says where it was at some moment, not where it is
    let updated = t.LastUpdatedTime()?.UniversalTime;
    let f = unsafe { windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime() };
    let late = ((i64::from(f.dwHighDateTime) << 32 | i64::from(f.dwLowDateTime)) - updated) as f32 / 1e7;
    let at = secs(t.Position()?) + if playing && (0.0..7200.0).contains(&late) { late } else { 0.0 };
    Ok(Song { title: p.Title()?.to_string(), artist: p.Artist()?.to_string(), playing, at, since: Some(Instant::now()), long: secs(t.EndTime()?) - secs(t.StartTime()?), words: vec![] })
}
fn cover(s: &GlobalSystemMediaTransportControlsSession) -> Result<Vec<u8>> {
    use windows::Storage::Streams::DataReader;
    let i = s.TryGetMediaPropertiesAsync()?.join()?.Thumbnail()?.OpenReadAsync()?.join()?;
    let n = i.Size()?.min(8 << 20) as u32;
    let r = DataReader::CreateDataReader(&i)?;
    r.LoadAsync(n)?.join()?;
    let mut b = vec![0; r.UnconsumedBufferLength()? as usize];
    r.ReadBytes(&mut b)?;
    Ok(b)
}
/// The words of a song, from this PC or from lrclib.net. Only called after the person said yes to it.
fn words(s: &Song, keep: &Path) -> Vec<(f32, String)> {
    let file = keep.join(format!("{}.lrc", desk_model::rules::key([s.id().as_bytes()])));
    if let Ok(t) = std::fs::read_to_string(&file) {
        return lyrics(&t);
    }
    let q = |t: &str| t.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let url = format!("https://lrclib.net/api/search?track_name={}&artist_name={}", q(&s.title), q(&s.artist));
    let get = || -> Result<String> {
        let c = windows::Web::Http::HttpClient::new()?;
        Ok(c.GetStringAsync(&windows::Foundation::Uri::CreateUri(&HSTRING::from(url))?)?.join()?.to_string())
    };
    let Ok(t) = get() else { return vec![] };
    let Ok(serde_json::Value::Array(l)) = serde_json::from_str(&t) else { return vec![] };
    // the one with the same length: other versions have other times
    let best = l.iter().filter(|x| x["syncedLyrics"].as_str().is_some_and(|t| t.len() < 200_000)).min_by_key(|x| (x["duration"].as_f64().unwrap_or(1e6) - f64::from(s.long)).abs() as i64).filter(|x| s.long <= 0.0 || (x["duration"].as_f64().unwrap_or(0.0) - f64::from(s.long)).abs() < 8.0);
    let text = best.and_then(|x| x["syncedLyrics"].as_str()).unwrap_or_default();
    let _ = std::fs::create_dir_all(keep);
    let _ = std::fs::write(file, text); // also when there are none: it is not asked again
    lyrics(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_library_says_what_was_played() {
        let v = serde_json::json!({"games": [
            {"id": "a", "name": "Hades", "exePath": "C:/h.exe", "args": "-w", "lastPlayedAt": 5, "shop": {"last": 9}},
            {"id": "b", "name": "Rust", "exePath": "", "store": "Steam", "storeId": "252490", "lastPlayedAt": 7},
            {"id": "c", "name": "Bad", "exePath": "", "store": "Steam", "storeId": "1&x"},
            {"id": "d", "name": "Hidden", "exePath": "C:/x.exe", "hidden": true, "lastPlayedAt": 99}],
            "sessions": [{"game": "a", "start": 1000, "seconds": 90}, {"game": "b", "start": 700_000_000, "seconds": 4000}]});
        let (g, picks, p) = games(&v, &Pictures::default(), &Games::default(), 700_100_000);
        assert_eq!(picks, g);
        assert_eq!(g.iter().map(|g| (g.name.as_str(), g.open.0.as_str())).collect::<Vec<_>>(), [("Hades", "C:/h.exe"), ("Rust", "steam://rungameid/252490")]);
        let p = p.unwrap();
        assert_eq!((p.name.as_str(), p.seconds, p.week), ("Rust", 4000, 4000));
        assert_eq!((time(30), time(4000), ago(90_000_000, Lang::Pt), ago(3_700_000, Lang::En)), ("1 min".into(), "1 h 06 min".into(), "ontem".into(), "1 h ago".into()));
    }
    #[test]
    fn games_come_with_pictures_with_or_without_the_file_of_them() {
        let d = std::env::temp_dir().join(format!("desk-feed-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let file = |n: &str| {
            let f = d.join(n);
            std::fs::write(&f, b"x").unwrap();
            f.to_string_lossy().into_owned()
        };
        let (own, art, ico, exe) = (file("own.png"), file("art.img"), file("g.ico"), file("g.exe"));
        let gone = d.join("gone.png").to_string_lossy().into_owned();
        let v = serde_json::json!({"games": [
            {"id": "a", "name": "A", "exePath": exe, "coverPath": own, "lastPlayedAt": 3},
            {"id": "b", "name": "B", "exePath": exe, "coverPath": gone, "shop": {"icon": ico}, "lastPlayedAt": 2},
            {"id": "c", "name": "C", "exePath": exe, "lastPlayedAt": 1}]});
        std::fs::write(d.join("library.json"), v.to_string()).unwrap();
        let read = || shelf(&d, 0, &Games::default()).unwrap().0.into_iter().map(|g| [g.cover, g.icon].map(|p| p.to_string_lossy().into_owned())).collect::<Vec<_>>();
        let without = [[own.clone(), exe.clone()], [String::new(), ico.clone()], [String::new(), exe.clone()]];
        assert_eq!(read(), without);
        for broken in ["", "{\"games\":", "[1]"] {
            std::fs::write(d.join(PICTURES), broken).unwrap();
            assert_eq!(read(), without, "{broken}");
        }
        // what it says counts while its files are there
        let p = serde_json::json!({"games": {"b": {"cover": art, "icon": exe}, "c": {"cover": gone, "icon": gone}}});
        std::fs::write(d.join(PICTURES), p.to_string()).unwrap();
        assert_eq!(read(), [[own, exe.clone()], [art, exe.clone()], [String::new(), exe]]);
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn the_widget_has_what_was_chosen_and_the_menus_the_last_played() {
        // twenty games, the first one the last played
        let all: Vec<_> = (0..20).map(|n| serde_json::json!({"id": format!("g{n}"), "name": format!("G{n}"), "exePath": "C:/g.exe", "lastPlayedAt": 100 - n})).collect();
        let v = serde_json::json!({ "games": all });
        let ids = |l: &[Game]| l.iter().map(|g| g.id.clone()).collect::<Vec<_>>();
        let list = |l: &[&str]| l.iter().map(ToString::to_string).collect::<Vec<_>>();
        let read = |c: &Games| {
            let (recent, picks, _) = games(&v, &Pictures::default(), c, 0);
            assert_eq!(ids(&recent), (0..8).map(|n| format!("g{n}")).collect::<Vec<_>>(), "{c:?}");
            ids(&picks)
        };
        assert_eq!(read(&Games::default()), ["g0", "g1", "g2", "g3"]);
        let mut c = Games { pinned: list(&["g19", "gone"]), hidden: list(&["g0"]), ..Default::default() };
        assert_eq!(read(&c), ["g19", "g1", "g2", "g3"]);
        c.count = Some(12);
        assert_eq!(read(&c).len(), 12);
        c.only = true;
        assert_eq!(read(&c), ["g19"]);
        // what the person presses is found also when it is not among the last played
        let (recent, picks, _) = games(&v, &Pictures::default(), &c, 0);
        let news = News { games: recent, picks, ..Default::default() };
        assert!(news.game("g19").is_some() && news.game("g7").is_some() && news.game("g15").is_none());
    }
    #[test]
    fn each_widget_of_games_has_what_its_own_choice_gives() {
        let all: Vec<_> = (0..6).map(|n| serde_json::json!({"id": format!("g{n}"), "name": format!("G{n}"), "exePath": "C:/g.exe", "lastPlayedAt": 100 - n})).collect();
        let v = serde_json::json!({ "games": all });
        let (one, two) = (Games { count: Some(2), ..Default::default() }, Games { count: Some(3), pinned: vec!["g5".into()], ..Default::default() });
        let (games, shelves, _) = shelves(&v, &Pictures::default(), &[one.clone(), two.clone()], 0);
        let news = News { games, picks: shelves[0].clone(), shelves: [one.clone(), two.clone()].into_iter().zip(shelves).collect(), ..Default::default() };
        let ids = |c: &Games| news.picks_of(c).iter().map(|g| g.id.clone()).collect::<Vec<_>>();
        assert_eq!((ids(&one), ids(&two), ids(&Games::default())), (vec!["g0".into(), "g1".into()], vec!["g5".into(), "g0".into(), "g1".into()], vec!["g0".to_string(), "g1".into()]));
        // each one once, whoever shows it
        let mut faces: Vec<_> = news.faces().map(|g| g.id.clone()).collect();
        faces.sort();
        assert_eq!(faces, ["g0", "g1", "g2", "g3", "g4", "g5"]);
    }
    #[test]
    fn the_graphs_keep_the_last_readings_only() {
        let mut n = News::default();
        n.remember();
        assert_eq!(n.past.each_ref().map(Vec::len), [0, 0, 1]);
        for i in 0..200 {
            n.machine = Machine { cpu: 0.5, ram: i as f32 / 200.0, gpu: Some(Card { busy: 0.1, ..Default::default() }) };
            n.remember();
        }
        assert_eq!(n.past.each_ref().map(Vec::len), [PAST; 3]);
        assert_eq!(n.past[2][PAST - 1], 199.0 / 200.0);
    }
    #[test]
    fn the_readings_of_this_pc_make_sense() {
        let mut m = Meter::default();
        // the time at rest that Windows tells goes back a little now and then
        for before in [None, Some((u64::MAX, 1)), Some((0, 1))] {
            m.before = before;
            let r = m.read();
            assert!((0.0..=1.0).contains(&r.cpu) && r.cpu.is_sign_positive() && r.ram > 0.0 && r.ram <= 1.0, "{before:?} {r:?}");
        }
        assert!(pc().0 <= 2);
    }
    #[test]
    fn this_repository_is_read() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
        let r = repo(here);
        assert!(!r.name.is_empty() && !r.branch.is_empty() && touched(here).is_some(), "{r:?}");
        assert!(repositories(&[here.parent().unwrap().into()]).iter().any(|d| d == here));
    }
    #[test]
    fn a_waiting_port_has_a_name() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        // the ones that Windows gives out are not of a server; the reading itself has to work
        drop(l);
        assert!(ports().iter().all(|p| p.1 > 0 && !p.0.is_empty()));
        let mut m = Meter::default();
        m.read();
        std::thread::sleep(Duration::from_millis(300));
        let x = m.read();
        assert!((0.0..=1.0).contains(&x.cpu) && x.ram > 0.0 && x.gpu.is_none_or(|g| g.busy <= 1.0 && !g.name.is_empty()));
    }
}
