//! Asks every source, each on its own thread, and puts the answers in a list where a row, once shown, never moves or
//! changes under the mouse.
use super::catalog::{self, Catalog};
use super::install::{Point, last_point};
use super::page::count;
use super::plan::*;
use super::store::{Choices, Last};
use super::{HURRY, ONE, alone, blockers, devices, left_on, lock, reboot_pending, reg, unlock};
use dh_core::i18n::I18n;
use dh_core::nav::{self, Note};
use dh_core::theme::P;
use dh_core::work::{self, Out};
use dh_core::{proc, sys, web};
use eframe::egui::Color32;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

/// NVIDIA answered, and has nothing for this card any more. The page puts it into words.
pub const NO_NEWER: &str = "no newer driver";
pub const AMD_PAGE: &str = "https://www.amd.com/en/support/download/drivers.html";

/// What the servers need to know about this PC.
#[derive(Clone, Debug, Default)]
pub struct Pc {
    pub build: u32,
    /// As the catalogue writes it: AMD64 or ARM64.
    pub arch: String,
    pub laptop: bool,
    pub cpu: String,
    pub board: String,
}
impl Pc {
    fn read() -> Self {
        use windows::Win32::System::Power::{POWER_PLATFORM_ROLE_V2, PlatformRoleMobile, PowerDeterminePlatformRoleEx};
        Self {
            build: reg::<String>(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|b| b.parse().ok()).unwrap_or(0),
            arch: reg::<String>(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment", "PROCESSOR_ARCHITECTURE").unwrap_or("AMD64".into()).to_uppercase(),
            laptop: unsafe { PowerDeterminePlatformRoleEx(POWER_PLATFORM_ROLE_V2) } == PlatformRoleMobile,
            cpu: reg(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default(),
            board: reg(r"HARDWARE\DESCRIPTION\System\BIOS", "BaseBoardManufacturer").unwrap_or_default(),
        }
    }
}

/// What Windows Update said.
#[derive(Clone, Debug, PartialEq)]
pub enum Wu {
    Ok,
    /// Turned off on this PC; can be turned on for a while.
    Blocked(Vec<Blocker>),
    Offline,
    Failed(String),
    /// The search ended before it answered.
    Stopped,
}

/// One piece of a search, as soon as it is known.
pub enum News {
    /// The devices, the PC, and whether Windows waits for a restart.
    Devices(Vec<Device>, Pc, bool),
    Restore(Option<Point>),
    Maker(Vendor, Vec<Package>, Vec<String>),
    Updates(Vec<Update>, Wu),
    /// The catalogue: devices looked up so far, of how many.
    Looking(usize, usize),
    Catalog(Vec<Found>, Option<String>),
}

const SESSION: &str = "$ErrorActionPreference = 'Stop'
function Hr($e) { $x = $e.Exception; while ($x.InnerException) { $x = $x.InnerException }; '{0:X8} {1}' -f $x.HResult, $x.Message }
try {
  $session = New-Object -ComObject Microsoft.Update.Session
  $session.ClientApplicationID = 'DarkHub'
  $s = $session.CreateUpdateSearcher(); $s.ServerSelection = 2; $s.Online = $ONLINE
  $res = $s.Search(\"IsInstalled=0 and Type='Driver' and IsHidden=0\")
} catch { throw (Hr $_) }
";
/// PowerShell: `$res` is what Windows Update has for this PC. Without `online` it only says what it already knew.
pub fn session(online: bool) -> String {
    SESSION.replace("$ONLINE", if online { "$true" } else { "$false" })
}
/// While DarkHub is being developed, `DARKHUB_WU_OFFLINE` keeps it from asking Microsoft's server.
pub fn online() -> bool {
    !(cfg!(debug_assertions) && std::env::var_os("DARKHUB_WU_OFFLINE").is_some())
}

fn search_updates(online: bool, stop: &AtomicBool) -> Result<Vec<Update>, String> {
    let mut json = String::new();
    proc::ps_lines(&format!("{}
$l = @(foreach ($u in $res.Updates) {{ [pscustomobject]@{{ id = \"$($u.Identity.UpdateID)\"; title = \"$($u.Title)\"; class = \"$($u.DriverClass)\"; hardwareId = \"$($u.DriverHardwareID)\"; size = [long]$u.MaxDownloadSize
  date = $(if ($u.DriverVerDate) {{ ([datetime]$u.DriverVerDate).ToString('yyyy-MM-dd') }}) }} }})
ConvertTo-Json -InputObject $l -Compress", session(online)), Duration::from_secs(600), stop, |l| json += &l)?;
    serde_json::from_str(&json).map(|v| updates(&v)).map_err(|e| e.to_string())
}

/// `force`: switch Windows Update on for this, when something has turned it off.
fn ask_update(force: bool, online: bool, stop: &AtomicBool) -> (Vec<Update>, Wu) {
    let blocked = blockers();
    if !blocked.is_empty() && !force {
        return (vec![], Wu::Blocked(blocked));
    }
    let mut r = if force { unlock(true) } else { Ok(()) }.and_then(|()| search_updates(online, stop));
    if force && let Err(e) = lock() {
        r = r.and(Err(e));
    }
    match r {
        Ok(u) => (u, Wu::Ok),
        Err(e) => (vec![], match hint(&e).map(|h| h.1) {
            Some("service") if !force => Wu::Blocked(vec![Blocker::Service]),
            Some("network") => Wu::Offline,
            _ => Wu::Failed(e),
        }),
    }
}

type Get<'a> = &'a dyn Fn(&str) -> Result<String, String>;
/// The packages, and what went wrong with each card: an old card without a new driver does not take it from the others.
/// `size` asks the server how big one is.
fn maker(v: Vendor, cards: &[&Device], pc: &Pc, get: Get, size: &dyn Fn(&str) -> u64) -> (Vec<Package>, Vec<String>) {
    let (mut out, mut errors): (Vec<Package>, Vec<String>) = (vec![], vec![]);
    match v {
        Vendor::Nvidia => {
            for d in cards {
                let answer = nvidia_url(&d.number(), pc.build, pc.laptop).ok_or("PCI id".to_string()).and_then(|u| get(&u)).and_then(|s| serde_json::from_str::<serde_json::Value>(&s).map_err(|e| e.to_string()));
                let answer = answer.and_then(|a| nvidia_answer(&a).ok_or_else(|| if a["criteria"]["IsSupported"]["state"] == "true" { "--" } else { NO_NEWER }.to_string()));
                match answer {
                    // two cards usually share one package
                    Ok(p) => match out.iter_mut().find(|o| o.url == p.url) {
                        Some(o) => o.cards.push(d.id.clone()),
                        None => out.push(Package { cards: vec![d.id.clone()], size: size(&p.url), installed: if d.needs() { String::new() } else { nvidia_version(&d.version) }, ..p }),
                    },
                    Err(e) => errors.push(format!("{}: {e}", d.name)),
                }
            }
        }
        // the tool picks the driver by itself, so there is nothing to compare: only for a card that needs one
        Vendor::Amd if cards.iter().any(|d| d.needs()) => match get(AMD_PAGE).and_then(|p| amd_page(&p).ok_or("drivers.amd.com: --".into())) {
            Ok((version, url)) => out.push(Package { vendor: v, cards: cards.iter().map(|d| d.id.clone()).collect(), title: "AMD Software: Adrenalin Edition".into(), version, installed: String::new(), date: String::new(), url, size: 0, notes: String::new() }),
            Err(e) => errors.push(e),
        },
        _ => {}
    }
    (out, errors)
}
fn length(url: &str) -> u64 {
    web::agent(Duration::from_secs(10)).head(url).call().ok().and_then(|r| r.headers().get("content-length")?.to_str().ok()?.parse().ok()).unwrap_or(0)
}

/// Everything, each source on its own thread. The catalogue comes last: it is only asked for what is still missing, and
/// for newer drivers too when Windows Update did not answer.
pub fn run(out: &Out<News>, force: bool) {
    let _one = alone();
    if out.stopped() {
        return;
    }
    if left_on() {
        let _ = lock(); // DarkHub closed in the middle last time; what fails stays in the file
    }
    let (devices, pc) = (devices(), Pc::read());
    out.send(News::Devices(devices.clone(), pc.clone(), reboot_pending()));
    let get = |u: &str| catalog::get(u, out.flag());
    let ask = |v: Vendor| {
        let (p, e) = maker(v, &devices.iter().filter(|d| d.gpu == Some(v)).collect::<Vec<_>>(), &pc, &get, &length);
        out.send(News::Maker(v, p.clone(), e));
        p
    };
    std::thread::scope(|s| {
        s.spawn(|| out.send(News::Restore(last_point()))); // Windows may take long to say it: no source waits for it
        let makers = [Vendor::Nvidia, Vendor::Amd].map(|v| (v, s.spawn(move || ask(v))));
        let (updates, wu) = ask_update(force, online(), out.flag());
        out.send(News::Updates(updates.clone(), wu.clone()));
        let packages = makers.into_iter().flat_map(|(v, m)| m.join().unwrap_or_else(|_| {
            out.send(News::Maker(v, vec![], vec!["--".into()]));
            vec![]
        })).collect::<Vec<_>>();
        if out.stopped() {
            return;
        }
        let left = uncovered(&devices, &plan(&devices, &updates, &packages, &[]), wu != Wu::Ok);
        let (found, error) = Catalog::new(pc.build, &pc.arch, &get).for_devices(&left, &|n, all| {
            out.send(News::Looking(n, all));
        });
        out.send(News::Catalog(found, error));
    });
}

/// What is known so far. The rows of a source come in only when it and the ones before it have answered.
#[derive(Clone, Default)]
pub struct Search {
    pub devices: Vec<Device>,
    pub pc: Pc,
    pub reboot: bool,
    pub restore: Option<Point>,
    pub items: Vec<Item>,
    /// What the search before had from the sources that did not answer yet.
    pub old: Vec<Item>,
    pub packages: Vec<Package>,
    pub errors: Vec<(Vendor, String)>,
    /// `None`: no answer yet.
    pub wu: Option<Wu>,
    pub looking: (usize, usize),
    /// The catalogue did not answer for everything.
    pub catalog_error: Option<String>,
    pub updates: Vec<Update>,
    pub found: Vec<Found>,
    /// By `Source::part`.
    pub answered: [bool; 4],
    /// The same, for the ones that the search did not wait for: neither "nothing new" nor "no answer".
    pub cut: [bool; 4],
    /// Installed since the search.
    pub done: Vec<String>,
}

impl Search {
    /// A new search begins. What is on the screen stays until its source answers.
    pub fn again(&mut self) {
        let old = self.items.drain(..).chain(self.old.drain(..)).collect();
        // until the PC restarts, Windows Update goes on offering what was just installed
        let done = if self.reboot { std::mem::take(&mut self.done) } else { vec![] };
        *self = Self { devices: std::mem::take(&mut self.devices), pc: std::mem::take(&mut self.pc), reboot: self.reboot, restore: self.restore, old, done, ..Default::default() };
    }
    /// What a search of another time found, for the sources that did not answer yet.
    pub fn before(&mut self, old: Vec<Item>) {
        self.old = old;
        self.sort();
    }
    pub fn take(&mut self, n: News) {
        match n {
            News::Devices(d, pc, reboot) => (self.devices, self.pc, self.reboot) = (d, pc, reboot),
            News::Restore(p) => self.restore = p,
            News::Looking(n, all) => self.looking = (n.max(self.looking.0), all),
            News::Maker(v, p, e) => {
                self.answered[Source::Maker(v).part()] = true;
                self.packages.extend(p);
                self.errors.extend(e.into_iter().map(|e| (v, e)));
            }
            News::Updates(u, wu) => {
                self.answered[Source::Update.part()] = true;
                (self.updates, self.wu) = (u, Some(wu));
            }
            News::Catalog(f, e) => {
                self.answered[Source::Catalog.part()] = true;
                (self.found, self.catalog_error) = (f, e);
            }
        }
        self.sort();
    }
    /// Nothing more comes. The list does not wait for a source that did not answer, and `cut` remembers which.
    pub fn end(&mut self) {
        self.cut = self.answered.map(|a| !a);
        self.answered = [true; 4];
        self.wu.get_or_insert(Wu::Stopped);
        self.sort();
    }
    pub fn incomplete(&self) -> bool {
        self.cut.contains(&true)
    }
    pub fn was_cut(&self, s: Source) -> bool {
        self.cut.get(s.part()).is_some_and(|c| *c)
    }
    /// Its rows are the final ones.
    pub fn ready(&self, s: Source) -> bool {
        self.answered.iter().take(s.part() + 1).all(|a| *a)
    }
    pub fn answered(&self, s: Source) -> bool {
        self.answered.get(s.part()).is_some_and(|a| *a)
    }
    fn sort(&mut self) {
        let of = |s: Source| self.ready(s);
        let updates = if of(Source::Update) { &self.updates[..] } else { &[] };
        let found = if of(Source::Catalog) { &self.found[..] } else { &[] };
        let packages: Vec<Package> = self.packages.iter().filter(|p| of(Source::Maker(p.vendor))).cloned().collect();
        let mut items = plan(&self.devices, updates, &packages, found);
        items.retain(|i| !self.done.contains(&i.id));
        let old = std::mem::take(&mut self.old).into_iter().filter(|i| !self.ready(i.source)).collect();
        (self.items, self.old) = (items, old);
    }
    /// How the devices are now, maybe after an installation: without the rows that are done.
    pub fn changed(&mut self, devices: Vec<Device>, reboot: bool, done: impl IntoIterator<Item = String>) {
        self.done.extend(done);
        (self.devices, self.reboot) = (devices, reboot);
        for p in self.packages.iter_mut().filter(|p| p.vendor == Vendor::Nvidia) {
            if let Some(d) = self.devices.iter().find(|d| p.cards.contains(&d.id) && !d.needs()) {
                p.installed = nvidia_version(&d.version);
            }
        }
        self.sort();
    }

    /// Without what the person does not want to hear about.
    pub fn asks(&self, c: &Choices) -> usize {
        self.items.iter().filter(|i| i.wanted() && !c.ignores(i)).count()
    }
    pub fn missing(&self) -> usize {
        self.devices.iter().filter(|d| d.needs()).count()
    }
    pub fn card(&self) -> Option<&Device> {
        self.devices.iter().filter(|d| d.display).max_by_key(|d| (d.gpu.is_some(), d.dedicated(), d.vram))
    }
    pub fn package(&self, d: &Device) -> Option<&Package> {
        self.packages.iter().find(|p| p.cards.contains(&d.id))
    }
    /// Intel's server refuses this program (403), so the person downloads there and `add_intel` takes the file: the page
    /// for the chip in this PC.
    pub fn intel(&self) -> Option<&'static str> {
        self.devices.iter().find(|d| d.gpu == Some(Vendor::Intel)).and_then(|d| intel_page(&d.number(), &self.pc.cpu))
    }
    /// The package the person downloaded from Intel's page. Gives back the item to install.
    pub fn add_intel(&mut self, file: &Path, size: u64) -> Option<Item> {
        if !intel_package(file) {
            return None;
        }
        self.packages.retain(|p| p.vendor != Vendor::Intel);
        self.packages.push(Package {
            vendor: Vendor::Intel, cards: self.devices.iter().filter(|d| d.gpu == Some(Vendor::Intel)).map(|d| d.id.clone()).collect(),
            title: file.file_name()?.to_string_lossy().into_owned(), version: String::new(), installed: String::new(), date: String::new(), url: file.display().to_string(), size, notes: String::new(),
        });
        self.sort();
        self.packages.last().map(|p| package_item(p, &self.devices))
    }
}

/// What the rest of DarkHub shows about the drivers. Read on every frame.
#[derive(Default)]
pub struct Seen {
    updates: AtomicUsize,
    missing: AtomicUsize,
    /// The page searched by itself: the check in the background has nothing to add.
    fresh: AtomicBool,
}
impl Seen {
    pub fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        match (self.missing.load(Relaxed), self.updates.load(Relaxed)) {
            (0, 0) => None,
            (0, u) => Some((count(u, t.tx("1 atualização", "1 update"), t.tx("atualizações", "updates")), P.corona)),
            (m, _) => Some((count(m, t.tx("1 sem driver", "1 without driver"), t.tx("sem driver", "without driver")), P.bad)),
        }
    }
    /// The page has it all: the badge, and the notes on the home page for what is still to do.
    pub fn set(&self, s: &Search, c: &Choices) {
        self.fresh.store(true, Relaxed);
        self.updates.store(s.asks(c), Relaxed);
        self.missing.store(s.missing(), Relaxed);
        for id in ["driver-generic", "driver-missing", "driver-updates"] {
            nav::unnote(id);
        }
        notes(s, c).into_iter().for_each(nav::note);
    }
}
fn notes(s: &Search, c: &Choices) -> Vec<Note> {
    let note = |id, icon, text: [String; 2], tab: &str, bad| Note { id, icon, text, page: "driver", tab: tab.into(), bad };
    let mut l = vec![];
    let generic = s.devices.iter().find(|d| d.reason == Some(Reason::Generic));
    if let Some(d) = generic {
        let v = d.gpu.map_or("", Vendor::name);
        l.push(note("driver-generic", "Gpu", [format!("A placa de vídeo {v} está sem o driver dela: os jogos ficam muito lentos"), format!("The {v} graphics card is running without its driver: games are very slow")], "pc", true));
    }
    match s.missing() - generic.is_some() as usize {
        0 => {}
        1 => l.push(note("driver-missing", "Puzzle", ["Um dispositivo do PC está sem driver".into(), "One device of the PC has no working driver".into()], "pc", true)),
        n => l.push(note("driver-missing", "Puzzle", [format!("{n} dispositivos do PC estão sem driver"), format!("{n} devices of the PC have no working driver")], "pc", true)),
    }
    match s.asks(c) {
        0 => {}
        1 => l.push(note("driver-updates", "DownloadCloud", ["Tem um driver mais novo para o seu PC".into(), "There is a newer driver for your PC".into()], "updates", false)),
        n => l.push(note("driver-updates", "DownloadCloud", [format!("Tem {n} drivers mais novos para o seu PC"), format!("There are {n} newer drivers for your PC")], "updates", false)),
    }
    l
}

/// Once, some time after DarkHub opens: NVIDIA's answer and what Windows Update already knew. It waits for the PC to be
/// free, and gives way to the page.
pub fn background(seen: &Arc<Seen>) {
    if left_on() {
        let _one = alone();
        let _ = lock(); // DarkHub closed halfway last time; what fails stays in the file, and the page says so
    }
    std::thread::sleep(Duration::from_secs(25));
    work::quiet();
    while !proc::busy().is_empty() || sys::in_use().full_screen {
        std::thread::sleep(Duration::from_secs(60));
    }
    let Ok(_one) = ONE.try_lock() else { return };
    if seen.fresh.load(Relaxed) {
        return;
    }
    let (devices, pc) = (devices(), Pc::read());
    let get = |u: &str| catalog::get(u, &HURRY);
    let (p, e) = maker(Vendor::Nvidia, &devices.iter().filter(|d| d.gpu == Some(Vendor::Nvidia)).collect::<Vec<_>>(), &pc, &get, &length);
    let (u, wu) = ask_update(false, false, &HURRY);
    if HURRY.load(Relaxed) {
        return;
    }
    let mut s = Search::default();
    [News::Devices(devices, pc, false), News::Maker(Vendor::Nvidia, p, e), News::Updates(u, wu)].into_iter().for_each(|n| s.take(n));
    // what only the whole search finds stays as it was
    let rest = Last::load().items.into_iter().filter(|i| i.source.part() > Source::Update.part());
    Last { at: chrono::Utc::now().timestamp_millis(), items: s.items.iter().cloned().chain(rest).collect() }.save();
    seen.set(&s, &Choices::load());
    seen.fresh.store(false, Relaxed);
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::driver::plan::tests::{card, package};
    fn dev(id: &str, code: u32) -> Device {
        Device::new(Raw { id: id.into(), name: id.into(), class: "Net".into(), code, ids: vec![id.into()], ..Default::default() })
    }
    fn up(n: char, on: &str) -> Update {
        updates(&serde_json::json!([{ "id": format!("{0}{0}{0}{0}{0}{0}{0}{0}-1111-1111-1111-111111111111", n), "title": "Some - Net - 9.9.9.9", "hardwareId": on }])).remove(0)
    }
    /// An NVIDIA card with a new driver, an AMD one without any, one that Windows Update knows and one it does not.
    fn answers() -> (News, [News; 4]) {
        let (nv, amd) = (Device::new(card("10DE", "2D05", "nvlddmkm", "RTX")), Device::new(card("1002", "73BF", "BasicDisplay", "Radeon")));
        let (net, odd) = (dev(r"PCI\NET", 28), dev(r"PCI\ODD", 28));
        let news = [
            News::Maker(Vendor::Nvidia, vec![Package { version: "630.00".into(), url: "https://nv".into(), ..package(Vendor::Nvidia, &[&nv], "621.47") }], vec![]),
            News::Updates(vec![up('1', r"PCI\NET"), up('2', r"PCI\VEN_10DE&DEV_2D05"), up('3', r"PCI\VEN_1002&DEV_73BF")], Wu::Ok),
            News::Maker(Vendor::Amd, vec![package(Vendor::Amd, &[&amd], "")], vec![]),
            News::Catalog(vec![Found { id: "c".into(), fixes: vec![odd.id.clone(), net.id.clone()], ..Default::default() }], None),
        ];
        (News::Devices(vec![nv, amd, net, odd], Pc::default(), false), news)
    }
    fn orders(n: usize) -> Vec<Vec<usize>> {
        if n == 0 {
            return vec![vec![]];
        }
        orders(n - 1).into_iter().flat_map(|o| (0..n).map(move |at| { let mut o = o.clone(); o.insert(at, n - 1); o })).collect()
    }
    #[test]
    fn a_row_never_changes_after_it_was_shown() {
        let mut ends = vec![];
        for order in orders(4) {
            let (first, mut news) = (answers().0, answers().1.map(Some));
            let mut s = Search { old: vec![Item { id: "ghost".into(), source: Source::Update, ..Default::default() }, Item { id: "late ghost".into(), source: Source::Catalog, ..Default::default() }], ..Default::default() };
            s.take(first);
            assert!(s.items.is_empty() && s.old.len() == 2);
            for n in &order {
                let before = s.items.clone();
                s.take(news[*n].take().unwrap());
                assert_eq!(s.items[..before.len()], before[..], "{order:?} at {n}: what was there is still there, the same and in the same place");
                assert_eq!((s.ready(Source::Update), s.ready(Source::Catalog)), (!s.old.iter().any(|i| i.id == "ghost"), s.old.is_empty()), "the old rows go when theirs answer");
            }
            ends.push(s.items);
        }
        assert_eq!(ends.len(), 24);
        assert!(ends.iter().all(|e| *e == ends[0]));
        assert_eq!(ends[0].iter().map(|i| (i.source, i.wanted(), i.recommended)).collect::<Vec<_>>(), [
            (Source::Maker(Vendor::Nvidia), true, false), (Source::Update, true, true), (Source::Update, true, true), (Source::Maker(Vendor::Amd), false, false), (Source::Catalog, true, true),
        ]);
        assert_eq!(ends[0][4].on, [r"PCI\ODD"], "Windows Update already has the other one");
    }
    #[test]
    fn nothing_is_final_before_its_turn() {
        let (first, [nv, wu, amd, cat]) = answers();
        let mut s = Search::default();
        s.take(first);
        s.take(cat);
        s.take(amd);
        s.take(wu);
        assert!(s.items.is_empty() && s.answered(Source::Update) && !s.ready(Source::Update));
        s.take(nv);
        assert_eq!((s.items.len(), s.asks(&Choices::default()), s.missing()), (5, 4, 3));
        s.end();
        assert!(!s.incomplete() && s.wu == Some(Wu::Ok), "everybody had answered");
        // again: everything stays on the screen, but waits
        s.again();
        assert_eq!((s.items.len(), s.old.len(), s.devices.len()), (0, 5, 4));
        s.take(answers().1.into_iter().next().unwrap());
        s.end();
        assert_eq!((s.items.len(), s.old.len(), &s.wu), (1, 0, &Some(Wu::Stopped)), "a source that was stopped, or died, does not leave the list waiting");
        assert_eq!((s.incomplete(), s.was_cut(Source::Maker(Vendor::Nvidia)), s.was_cut(Source::Update), s.was_cut(Source::Catalog), s.was_cut(Source::Maker(Vendor::Intel))), (true, false, true, true, false), "and is not taken for one that has nothing");
        s.again();
        assert!(!s.incomplete());
    }
    #[test]
    fn what_was_installed_leaves_the_list() {
        let (first, news) = answers();
        let mut s = Search::default();
        s.take(first);
        news.into_iter().for_each(|n| s.take(n));
        let mut now = s.devices.clone();
        now[0].version = "32.0.16.3000".into();
        s.changed(now, true, [s.items[1].id.clone()]);
        assert_eq!((s.items.len(), s.packages[0].installed.as_str()), (3, "630.00"), "the new driver of the card and the one that was done");
        // looked for again before the restart: Windows Update still has it, the list does not
        let done = s.done.clone();
        s.again();
        assert_eq!(s.done, done);
        s.reboot = false;
        s.again();
        assert!(s.done.is_empty(), "after the restart it is offered if it is offered");
    }
    #[test]
    fn one_old_card_does_not_stop_the_other() {
        let card = |dev: &str| Device { id: dev.into(), name: dev.into(), ids: vec![format!(r"PCI\VEN_10DE&DEV_{dev}")], ..Default::default() };
        let (old, new) = (card("1187"), card("2D05"));
        let get = |u: &str| Ok(if u.contains("1187") {
            r#"{"criteria":{"IsSupported":{"state":"false"}},"DriverAttributes":{"DownloadURL":"https://us.download.nvidia.com/a.exe","Version":"474.0"}}"#
        } else {
            r#"{"criteria":{"IsSupported":{"state":"true"}},"DriverAttributes":{"DownloadURL":"https://us.download.nvidia.com/b.exe","Version":"621.01"}}"#
        }.to_string());
        let (p, e) = maker(Vendor::Nvidia, &[&old, &new], &Pc::default(), &get, &|_| 7);
        assert_eq!((p.len(), p[0].cards.as_slice(), p[0].size, e), (1, &["2D05".to_string()][..], 7, vec![format!("1187: {NO_NEWER}")]));
    }
    #[test]
    fn what_the_home_page_says() {
        let c = Choices::default();
        let (first, news) = answers();
        let mut s = Search::default();
        s.take(first);
        news.into_iter().for_each(|n| s.take(n));
        let l = notes(&s, &c);
        assert_eq!(l.iter().map(|n| (n.id, n.tab.as_str(), n.bad)).collect::<Vec<_>>(), [("driver-generic", "pc", true), ("driver-missing", "pc", true), ("driver-updates", "updates", false)]);
        assert!(l[0].text[0].contains("AMD") && l[1].text[0].starts_with('2') && l[2].text[1].contains('4'));
        assert!(notes(&Search::default(), &c).is_empty());
        let (pt, en) = (I18n::new(dh_core::i18n::Lang::Pt), I18n::new(dh_core::i18n::Lang::En));
        let seen = |updates: usize, missing: usize| Seen { updates: updates.into(), missing: missing.into(), ..Default::default() };
        assert_eq!((seen(0, 0).badge(&pt), seen(1, 0).badge(&pt), seen(3, 2).badge(&en)), (None, Some(("1 atualização".into(), P.corona)), Some(("2 without driver".into(), P.bad))));
    }
    /// The answers of the real servers for this PC, and what Windows Update already knew. Nothing changes.
    #[test]
    #[ignore = "network"]
    fn live_search() {
        let (devices, pc) = (devices(), Pc::read());
        let get = |u: &str| catalog::get(u, crate::driver::never());
        let nv: Vec<&Device> = devices.iter().filter(|d| d.gpu == Some(Vendor::Nvidia)).collect();
        let t = std::time::Instant::now();
        println!("{pc:?}\n{:?}\n{:?}", maker(Vendor::Nvidia, &nv, &pc, &get, &length), t.elapsed());
        println!("{:?} {:?}", ask_update(false, false, crate::driver::never()), t.elapsed());
        println!("{:?} {:?}", get(AMD_PAGE).map(|p| amd_page(&p)), t.elapsed());
        let left = uncovered(&devices, &[], true);
        println!("{:?}", left.iter().map(|d| (&d.name, &d.version, &d.date)).collect::<Vec<_>>());
        let (f, e) = Catalog::new(pc.build, &pc.arch, &get).for_devices(&left, &|_, _| {});
        println!("{:#?} {e:?} {:?}", plan(&devices, &[], &[], &f), t.elapsed());
    }
}
