//! Presets and modules: packages that describe changes as data. Each change is recorded before it is made, and removing
//! the package puts every value back.
mod catalog;
mod ext;
mod frame;
mod import;
mod mcp;
mod model;
mod page;
mod preview;
mod widgets;

use crate::{Say, lock, say};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use dh_core::i18n::{I18n, Lang};
use dh_core::{settings, sys};
use dh_optimizer::engine::{Engine, Setting, State, Sys, Val, meets};
use model::{BUILTINS, Hardware, Risk, Step};
pub use page::Page;
pub use widgets::WIDGETS;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, TryLockError};

/// What `minApp` of a package is compared with. Packages count the releases of DarkHub, and this edition does what 0.10 does.
pub const VERSION: &str = "0.10.0";
/// Packages of the repository: the catalogue without the internet.
pub const SHIPPED: [(&str, &str); 3] = [
    ("pokeralho.gaming-essentials", include_str!("../../../../../docs/hub/examples/pokeralho.gaming-essentials.darkhub.json")),
    ("pokeralho.laptop-quiet", include_str!("../../../../../docs/hub/examples/pokeralho.laptop-quiet.darkhub.json")),
    ("pokeralho.privacy-lite", include_str!("../../../../../docs/hub/examples/pokeralho.privacy-lite.darkhub.json")),
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct TreeValue {
    /// Below the deleted key; empty for the key itself.
    at: String,
    name: String,
    kind: u32,
    /// Base64: a key can hold megabytes.
    data: String,
}
/// How to put one thing back.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
enum Undo {
    /// The Optimizer keeps what was there.
    Item(String),
    /// `made`: topmost key that did not exist.
    Set { on: Setting, prev: Option<Val>, made: Option<String> },
    Tree { key: String, keys: Vec<String>, values: Vec<TreeValue> },
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Record {
    pub pkg: Value,
    pub risk: Risk,
    pub at: String,
    #[serde(default)]
    pub source: Value,
    /// In the order the changes were made.
    #[serde(default)]
    undo: Vec<Undo>,
    /// Why the installation or the removal is not complete.
    #[serde(default)]
    pub problem: Option<String>,
    /// Brought from the Electron edition, which kept no way back for these.
    #[serde(default)]
    pub lost: Vec<String>,
}
impl Record {
    pub fn is_ext(&self) -> bool {
        self.pkg["type"] == "extension"
    }
}
#[derive(Serialize, Deserialize, Default)]
struct Data {
    #[serde(default)]
    packages: BTreeMap<String, Record>,
    /// An earlier version brought the extensions of the Electron edition, and only them.
    #[serde(default)]
    imported: bool,
    /// Installations of the Electron edition already brought: one removed here does not come back.
    #[serde(default)]
    seen: std::collections::BTreeSet<String>,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub index: usize,
    pub group: String,
    pub title: String,
    pub target: String,
    /// `None`: does not exist, or has no state.
    pub current: Option<String>,
    pub done: bool,
    pub missing: bool,
    pub note: String,
    pub requires_reboot: bool,
}
#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub ok: bool,
    pub pkg: Value,
    pub risk: Risk,
    pub official: bool,
    pub applicable: bool,
    pub not_for: Option<String>,
    pub rows: Vec<Row>,
    pub skipped: Vec<Row>,
    pub findings: Vec<ext::Finding>,
    pub installed: Option<String>,
}

/// A question to the person at the PC, from an assistant or an extension.
pub struct Ask {
    pub who: String,
    pub title: Say,
    pub preview: Option<Preview>,
    pub answer: std::sync::mpsc::Sender<bool>,
    /// When it came on screen, by the clock of the window.
    pub since: std::cell::Cell<Option<f64>>,
    /// Nobody waits for the answer any more.
    pub over: Arc<std::sync::atomic::AtomicBool>,
}

pub struct Hub {
    pub dir: PathBuf,
    /// Where the list of packages is kept, with what it takes to undo them. For real, a folder where only administrators
    /// write: removing a package writes to the registry whatever its record says.
    safe: PathBuf,
    data: Mutex<Data>,
    /// One writer of `data` at a time. The window asks for `data` on its way, and does not wait for the disk.
    disk: Mutex<()>,
    turn: Mutex<()>,
    sys: Box<dyn Sys>,
    engine: fn() -> &'static Engine,
    pub asks: Mutex<Vec<Ask>>,
    pub logs: Mutex<BTreeMap<String, Vec<(&'static str, String)>>>,
    /// What extensions with the permission may read; the page keeps it fresh.
    pub sensors: Mutex<Value>,
    store: Mutex<()>,
    pub ctx: OnceLock<eframe::egui::Context>,
    /// Counts changes of the installed list, for the screen.
    pub change: std::sync::atomic::AtomicU64,
    /// The data file could not be read, or had a package that breaks the rules, and was set aside.
    pub broken: bool,
    /// The data file is there and another program keeps it: nothing is written over it and nothing is installed.
    pub unread: bool,
    /// Folders of extensions under development, and what went wrong with each.
    pub dev: Mutex<BTreeMap<String, Option<Say>>>,
    /// Names of official packages of the Electron edition whose signature could not be checked yet.
    pub waiting: Mutex<Vec<String>>,
}

/// The one of this app. The first call reads files: never from `show`.
pub fn hub() -> &'static Arc<Hub> {
    static HUB: LazyLock<Arc<Hub>> = LazyLock::new(|| {
        let dir = settings::data_dir().join("hub");
        // of this account: records also undo what is only of the person
        let own = || Some(sys::admin_dir("Hub").ok()?.join(dh_core::user::me()?)).filter(|d| std::fs::create_dir_all(d).is_ok());
        let safe = if sys::elevated() && !settings::testing() { own() } else { None }; // only a test build runs without it
        let h = Hub::open(dir.clone(), safe.unwrap_or(dir), Box::new(dh_optimizer::win::Win), dh_optimizer::engine::engine);
        Arc::new(h)
    });
    &HUB
}

pub fn hardware() -> &'static Hardware {
    static HW: LazyLock<Hardware> = LazyLock::new(read_hardware);
    &HW
}
fn read_hardware() -> Hardware {
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::System::{Power::*, SystemInformation::GetPhysicallyInstalledSystemMemory};
    let mut hw = Hardware { os_build: dh_optimizer::win::windows_build(), darkos: sys::is_darkos(), chassis: "desktop", ..Default::default() };
    let cpu = dh_optimizer::win::text(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "VendorIdentifier").unwrap_or_default();
    hw.cpu_vendor = if cpu.contains("Intel") { Some("intel") } else if cpu.contains("AMD") { Some("amd") } else { None };
    unsafe {
        let mut kb = 0;
        if GetPhysicallyInstalledSystemMemory(&mut kb).is_ok() {
            hw.ram_gb = (kb + (1 << 19)) >> 20;
        }
        // what the maker declares: mobile and slate
        if [2, 8].contains(&PowerDeterminePlatformRoleEx(POWER_PLATFORM_ROLE_V2).0) {
            hw.chassis = "laptop";
        }
        if let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() {
            for a in (0..).map_while(|i| f.EnumAdapters1(i).ok()) {
                let Ok(d) = a.GetDesc1() else { continue };
                let vendor = match d.VendorId {
                    0x10de => "nvidia",
                    0x1002 | 0x1022 => "amd",
                    0x8086 => "intel",
                    _ => continue, // the software one, and virtual screens
                };
                let name = String::from_utf16_lossy(&d.Description).trim_end_matches('\0').to_string();
                // one entry for each screen of the same card
                if hw.gpu_names.contains(&name) {
                    continue;
                }
                let n = name.to_lowercase();
                hw.gpu_dedicated |= vendor == "nvidia" || ["radeon rx", "radeon pro", "radeon vii"].iter().any(|x| n.contains(x)) || vendor == "intel" && n.contains("arc") && d.DedicatedVideoMemory > 2 << 30;
                hw.gpu_names.push(name);
                if !hw.gpu_vendors.contains(&vendor) {
                    hw.gpu_vendors.push(vendor);
                }
            }
        }
    }
    hw.net_wired = wired();
    hw
}
fn wired() -> bool {
    use windows::Win32::NetworkManagement::{IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2}, Ndis::IfOperStatusUp};
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() {
            return false;
        }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        // bit 0: real hardware; 6: Ethernet
        let yes = rows.iter().any(|r| r.InterfaceAndOperStatusFlags._bitfield & 1 == 1 && r.Type == 6 && r.OperStatus == IfOperStatusUp);
        FreeMibTable(t.cast());
        yes
    }
}

const BUSY: (&str, &str) = ("Outra instalação está em andamento.", "Another installation is running.");
/// More than this below a key is not a setting somebody would delete with a package.
const TREE_MAX: usize = 1000;

impl Hub {
    pub fn open(dir: PathBuf, safe: PathBuf, sys: Box<dyn Sys>, engine: fn() -> &'static Engine) -> Self {
        // before the first start with a folder of its own, the list was among the files of the person
        let old = !safe.join("installed.json").exists();
        let from = if old { &dir } else { &safe };
        let f = from.join("installed.json");
        let (mut data, mut broken, mut unread) = (Data::default(), false, false);
        match settings::read(&f) {
            Ok(None) => {}
            Ok(Some(b)) => match serde_json::from_slice(&b) {
                Ok(d) => data = d,
                Err(_) => {
                    broken = true;
                    unread = std::fs::rename(&f, from.join("installed.broken.json")).is_err();
                }
            },
            Err(_) => unread = true,
        }
        let mut dev: Vec<String> = std::fs::read(from.join("dev.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // any program of the person writes there
        if from == &dir {
            let n = data.packages.len();
            data.packages = std::mem::take(&mut data.packages).into_iter().filter_map(|(id, r)| Some((id.clone(), checked(&id, r)?))).collect();
            broken |= data.packages.len() < n;
            dev.retain(|f| data.packages.values().any(|r| r.source["dev"] == f.as_str())); // a folder nobody approved is not loaded
        }
        let moved = old && safe != dir && !unread && f.exists();
        let dev = Mutex::new(dev.into_iter().map(|f| (f, None)).collect::<BTreeMap<_, _>>());
        let me = Self { dir, safe, data: Mutex::new(data), disk: Mutex::new(()), turn: Mutex::new(()), sys, engine, asks: Default::default(), logs: Default::default(), sensors: Default::default(), store: Mutex::new(()), ctx: OnceLock::new(), change: Default::default(), broken, unread, dev, waiting: Default::default() };
        if moved && me.write().is_ok() && me.dev_save(&lock(&me.dev)).is_ok() {
            _ = std::fs::rename(&f, me.dir.join("installed.old.json"));
        }
        me
    }
    /// What there is now, whoever changed it.
    fn write(&self) -> Result<(), Say> {
        self.readable()?;
        let _one = lock(&self.disk);
        let b = serde_json::to_vec(&*lock(&self.data)).expect("plain data");
        let r = settings::write_atomic(&self.safe.join("installed.json"), &b);
        self.change.fetch_add(1, std::sync::atomic::Ordering::Relaxed); // last: the window reads the list as soon as it sees this
        r.map_err(|e| say!("Não foi possível guardar a lista de pacotes: {}", "Could not save the package list: {}", e))
    }
    /// The list holds how to undo every package: one that could not be read is never replaced.
    fn readable(&self) -> Result<(), Say> {
        if self.unread {
            return Err(say!("A lista de pacotes não pôde ser lida, então nada foi mudado. Feche o programa que está usando o arquivo {} e abra o DarkHub de novo.", "The package list could not be read, so nothing was changed. Close the program that is using the file {} and open DarkHub again.", self.safe.join("installed.json").display()));
        }
        Ok(())
    }
    fn keep(&self, r: &Record) -> Result<(), Say> {
        lock(&self.data).packages.insert(r.pkg["id"].as_str().unwrap_or_default().into(), r.clone());
        self.write()
    }
    fn forget(&self, id: &str) -> Result<(), Say> {
        lock(&self.data).packages.remove(id);
        self.write()
    }
    pub fn list(&self) -> Vec<Record> {
        lock(&self.data).packages.values().cloned().collect()
    }
    pub fn record(&self, id: &str) -> Option<Record> {
        lock(&self.data).packages.get(id).cloned()
    }

    /// Asks in the DarkHub window, wherever the user is in it. No answer in 5 minutes is a no.
    pub fn ask(&self, who: &str, title: Say, preview: Option<Preview>) -> bool {
        let Some(c) = self.ctx.get() else { return false }; // no window yet, nobody to ask
        let (tx, rx) = std::sync::mpsc::channel();
        let over = Arc::<std::sync::atomic::AtomicBool>::default();
        {
            let mut q = lock(&self.asks);
            if q.len() >= 5 {
                return false; // nobody reads a pile of questions
            }
            q.push(Ask { who: who.into(), title, preview, answer: tx, since: Default::default(), over: over.clone() });
        }
        page::to_front();
        c.request_repaint();
        let yes = rx.recv_timeout(std::time::Duration::from_secs(300)).unwrap_or(false);
        over.store(true, std::sync::atomic::Ordering::Relaxed);
        c.request_repaint(); // an unanswered one leaves the screen
        yes
    }

    // ---- extensions under development

    /// `user`: chosen now by the person at the PC. A reload that asks for more than was approved asks again.
    pub fn dev_load(&self, folder: &str, user: bool) -> Result<Say, Say> {
        let r = self.dev_try(folder, user);
        let mut d = lock(&self.dev);
        if r.is_ok() || d.contains_key(folder) {
            let new = d.insert(folder.into(), r.as_ref().err().cloned()).is_none();
            if new {
                self.dev_save(&d)?;
            }
        }
        r
    }
    fn dev_try(&self, folder: &str, user: bool) -> Result<Say, Say> {
        if !ext::local(folder) {
            return Err(say!("A pasta precisa estar num disco deste PC.", "The folder must be on a disk of this PC."));
        }
        let pkg = ext::pack(std::path::Path::new(folder))?;
        if let Some(old) = self.record(pkg["id"].as_str().unwrap_or_default()).filter(|_| !user) {
            if old.pkg == pkg {
                return Ok(say!("Nada mudou.", "Nothing changed."));
            }
            model::check(&pkg, false).map_err(|e| model::all(&e))?;
            self.approve_growth(&old.pkg, &pkg, "DarkHub")?;
        }
        self.install(&pkg, false, json!({ "dev": folder }), true)
    }
    fn dev_save(&self, d: &BTreeMap<String, Option<Say>>) -> Result<(), Say> {
        Ok(settings::write_atomic(&self.safe.join("dev.json"), &serde_json::to_vec(&d.keys().collect::<Vec<_>>()).expect("plain data"))?)
    }
    pub fn dev_drop(&self, folder: &str) -> Result<(), Say> {
        let mut d = lock(&self.dev);
        d.remove(folder);
        self.dev_save(&d)
    }
    /// Reloads what changed on disk. Never returns.
    // shortcut: one look per second and one question at a time, ReadDirectoryChangesW when somebody develops ten at once
    fn dev_watch(&self) {
        let mut seen: BTreeMap<String, u64> = BTreeMap::new();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let all: Vec<String> = lock(&self.dev).keys().cloned().collect();
            for f in all {
                let now = stamp(std::path::Path::new(&f), 0);
                if seen.insert(f.clone(), now) != Some(now) {
                    _ = self.dev_load(&f, false); // kept in the list, for the screen
                    if let Some(c) = self.ctx.get() {
                        c.request_repaint();
                    }
                }
            }
        }
    }

    // ---- reading

    /// What the package would do here and how it is today. Changes nothing.
    pub fn inspect(&self, pkg: &Value, official: bool, lang: Lang) -> Result<Preview, Vec<model::Problem>> {
        let risk = model::check(pkg, official)?;
        let id = pkg["id"].as_str().unwrap_or_default();
        let old = model::too_old(pkg, VERSION).map(|v| if lang == Lang::Pt { format!("precisa do DarkHub {v} ou mais novo (este é o {VERSION})") } else { format!("needs DarkHub {v} or newer (this is {VERSION})") });
        let mut p = Preview { ok: true, pkg: pkg.clone(), risk, official, installed: self.record(id).map(|r| r.pkg["version"].as_str().unwrap_or_default().into()), ..Default::default() };
        if pkg["type"] == "extension" {
            p.rows = ext::rows(pkg, lang);
            p.findings = ext::scan(pkg);
            p.not_for = old;
            p.applicable = p.not_for.is_none();
            return Ok(p);
        }
        let hw = hardware();
        p.not_for = old.or_else(|| model::mismatch(&pkg["when"], hw));
        p.applicable = p.not_for.is_none();
        let t = I18n::new(lang);
        // read together: some of them ask programs of Windows
        let cat = dh_optimizer::catalog::catalog();
        let ask: Vec<_> = pkg["items"].as_array().into_iter().flatten().filter(|it| model::mismatch(&it["if"], hw).is_none()).filter_map(|it| if let Step::Item(id) = model::step(it) { cat.get(&id) } else { None }).collect();
        let states = if ask.is_empty() { Default::default() } else { let e = (self.engine)(); e.status_for(&ask, &e.sys.facts(), false) };
        for (i, it) in pkg["items"].as_array().into_iter().flatten().enumerate() {
            let step = model::step(it);
            if let Some(why) = model::mismatch(&it["if"], hw) {
                p.skipped.push(Row { target: why, ..self.row(i, it, &step, &t, None) });
                continue;
            }
            p.rows.push(self.row(i, it, &step, &t, Some(&states)));
        }
        Ok(p)
    }
    fn row(&self, index: usize, it: &Value, step: &Step, t: &I18n, states: Option<&std::collections::HashMap<String, dh_optimizer::engine::Status>>) -> Row {
        let read = states.is_some();
        let mut r = Row { index, note: it["note"].as_str().unwrap_or_default().into(), ..Default::default() };
        match step {
            Step::Item(id) | Step::Once(id) => {
                let once = matches!(step, Step::Once(_));
                let cat = dh_optimizer::catalog::catalog();
                r.group = t.tx("Ajuste do DarkHub", "DarkHub tweak").into();
                r.target = if once { t.tx("roda uma vez, não é desfeito", "runs once, is not undone") } else { t.t("hub.on") }.into();
                if let Some(item) = cat.get(id) {
                    (r.title, r.requires_reboot) = (item.title(t), item.reboot);
                }
                if read && !once {
                    match cat.get(id).and_then(|i| states?.get(&i.id)).map(|s| s.state.clone()) {
                        Some(State::On) => (r.done, r.current) = (true, Some(t.t("hub.on").into())),
                        Some(State::Off) => r.current = Some(t.t("hub.off").into()),
                        Some(State::Partial(a, b)) => r.current = Some(format!("{a}/{b}")),
                        Some(State::Unknown(_)) => r.current = Some("--".into()),
                        _ => r.missing = true,
                    }
                }
            }
            Step::Set { on, to, stop } => {
                match on {
                    Setting::Reg { key, name } => {
                        r.group = t.tx("Registro", "Registry").into();
                        r.title = format!("{key}\\{}", if name.is_empty() { t.tx("(Padrão)", "(Default)") } else { name });
                        r.target = to.as_ref().map_or(t.tx("apagar o valor", "delete the value").into(), model::show);
                    }
                    Setting::Piece(p) => {
                        let (kind, name) = p.split_once(':').unwrap_or(("", p));
                        r.group = if kind == "task" { t.tx("Tarefa agendada", "Scheduled task") } else { t.tx("Serviço", "Service") }.into();
                        r.title = name.into();
                        r.target = to.as_ref().map(|v| model::state_words(&model::show(v)).of(t).to_string()).unwrap_or_default();
                        if *stop {
                            r.target += t.tx(" e parar agora", " and stop now");
                        }
                    }
                }
                if read {
                    match self.sys.read(std::slice::from_ref(on)).remove(0) {
                        Ok(now) => {
                            r.done = match (to, &now) {
                                (Some(to), Some(now)) => meets(on, to, now),
                                (None, None) => true,
                                _ => false,
                            };
                            r.missing = now.is_none() && matches!(on, Setting::Piece(_));
                            r.current = now.map(|v| if let Val::Text(s) = &v { model::state_words(s).of(t).into() } else { model::show(&v) });
                        }
                        Err(_) => r.current = Some("--".into()),
                    }
                }
            }
            Step::Tree(key) => {
                r.group = t.tx("Registro", "Registry").into();
                r.title = key.clone();
                r.target = t.tx("apagar a chave inteira", "delete the whole key").into();
                if read {
                    match self.sys.key_exists(key) {
                        Ok(true) => r.current = Some(t.tx("existe", "exists").into()),
                        Ok(false) => r.done = true,
                        Err(_) => r.current = Some("--".into()),
                    }
                }
            }
        }
        r
    }

    // ---- changing

    /// One change at a time. An installation that died does not count as one that is running.
    fn turn(&self) -> Result<MutexGuard<'_, ()>, Say> {
        match self.turn.try_lock() {
            Err(TryLockError::WouldBlock) => Err(Say::new(BUSY.0, BUSY.1)),
            Err(TryLockError::Poisoned(p)) => Ok(p.into_inner()),
            Ok(g) => Ok(g),
        }
    }
    /// `replace`: an extension takes the place of its installed version, keeping its data.
    pub fn install(&self, pkg: &Value, official: bool, source: Value, replace: bool) -> Result<Say, Say> {
        let _turn = self.turn()?;
        self.put(pkg, official, source, replace)
    }
    fn put(&self, pkg: &Value, official: bool, source: Value, replace: bool) -> Result<Say, Say> {
        self.readable()?;
        let p = self.inspect(pkg, official, Lang::Pt).map_err(|e| model::all(&e))?;
        let id = pkg["id"].as_str().unwrap_or_default();
        if let Some(why) = &p.not_for {
            return Err(say!("Este pacote não é para este PC: {}", "This package is not for this PC: {}", why));
        }
        let was = self.record(id);
        let is_ext = pkg["type"] == "extension";
        if was.as_ref().is_some_and(|w| !(replace && is_ext && w.is_ext())) {
            return Err(say!("Já está instalado. Remova antes de instalar outra versão.", "Already installed. Remove it before installing another version."));
        }
        let mut rec = Record { pkg: pkg.clone(), risk: p.risk, at: was.map_or_else(|| chrono::Local::now().to_rfc3339(), |w| w.at), source, undo: vec![], problem: None, lost: vec![] };
        if is_ext {
            self.keep(&rec)?;
            return Ok(say!("Extensão instalada.", "Extension installed."));
        }
        let hw = hardware();
        let steps: Vec<Step> = pkg["items"].as_array().into_iter().flatten().filter(|it| model::mismatch(&it["if"], hw).is_none()).map(model::step).collect();
        // two packages on the same value would put back each other's
        for other in self.list() {
            if other.undo.iter().any(|u| steps.iter().any(|s| clash(u, s))) {
                return Err(say!("Conflito com o pacote instalado {}. Remova-o antes.", "Conflict with the installed package {}. Remove it first.", other.pkg["id"]));
            }
        }
        // on disk from the first change on: a crash in the middle leaves something to remove
        rec.problem = Some("instalação interrompida / installation interrupted".into());
        let mut said = (0, 0, false);
        for s in &steps {
            if let Err(why) = self.run(s, &mut rec, &mut said) {
                let left = self.restore(&mut rec);
                return Err(if left.is_empty() {
                    self.forget(id)?;
                    Say::new(format!("{} Nada ficou mudado.", why.pt), format!("{} Nothing was left changed.", why.en))
                } else {
                    rec.problem = Some(format!("{}; {}", why.pt, left.join("; ")));
                    self.keep(&rec)?;
                    Say::new(format!("{} Uma parte não voltou ao que era: {}. Remova o pacote para tentar de novo.", why.pt, left.join("; ")), format!("{} A part could not be put back: {}. Remove the package to try again.", why.en, left.join("; ")))
                });
            }
        }
        rec.problem = None;
        self.keep(&rec)?;
        let (n, missing, _) = said;
        let skipped = p.skipped.len() + missing;
        let mut m = say!("Instalado. Mudanças: {}.", "Installed. Changes: {}.", n);
        if skipped > 0 {
            m = Say::new(format!("{} Puladas por não servirem neste PC: {skipped}.", m.pt), format!("{} Skipped because they do not apply to this PC: {skipped}.", m.en));
        }
        if said.2 {
            m = Say::new(format!("{} Reinicie o Windows para concluir.", m.pt), format!("{} Restart Windows to finish.", m.en));
        }
        Ok(m)
    }

    /// `said`: changed, missing here, needs a restart.
    fn run(&self, s: &Step, rec: &mut Record, said: &mut (usize, usize, bool)) -> Result<(), Say> {
        let fail = |on: &dyn std::fmt::Display, e: String| say!("{}: {}.", "{}: {}.", on, e);
        match s {
            Step::Item(id) => {
                let e = (self.engine)();
                let now = e.status_of(id);
                let state = now.as_ref().map(|s| &s.state);
                if matches!(state, None | Some(State::Absent)) {
                    said.1 += 1;
                    return Ok(());
                }
                if state == Some(&State::On) {
                    return Ok(()); // the user's own choice: removing the package leaves it
                }
                // half applied by the user in the Optimizer: completed, but still theirs
                if !now.is_some_and(|s| s.ours) {
                    rec.undo.push(Undo::Item(id.clone()));
                    self.keep(rec)?;
                }
                let out = e.apply(id).map_err(|x| fail(id, x))?;
                // Windows guards some services even from administrators: the others count
                if out.changed == 0 && let Some((on, why)) = out.failed.first() {
                    return Err(fail(on, why.clone()));
                }
                said.0 += 1;
                said.2 |= e.cat.get(id).is_some_and(|i| i.reboot);
            }
            Step::Once(id) => {
                use dh_optimizer::maint;
                match id.as_str() {
                    "optimizer:cleanTemp" => _ = maint::clean_temp(),
                    "optimizer:cleanShaderCache" => _ = maint::clean_shaders().map_err(|e| fail(id, e))?,
                    "optimizer:flushDns" => maint::flush_dns().map_err(|e| fail(id, e))?,
                    "optimizer:optimizeRAM" => _ = maint::trim_ram(0, &[]),
                    "optimizer:optimizeAudioLatency" => _ = maint::audio().map_err(|e| fail(id, e))?,
                    "optimizer:deepCleanOneDrive" => _ = maint::remove_onedrive().map_err(|e| fail(id, e))?,
                    _ => return Err(fail(id, "unknown".into())),
                }
                said.0 += 1;
            }
            Step::Set { on, to, stop } => {
                let read = || self.sys.read(std::slice::from_ref(on)).remove(0).map_err(|e| fail(on, e));
                let prev = read()?;
                if let Setting::Piece(p) = on {
                    let Some(now) = &prev else {
                        said.1 += 1;
                        return Ok(());
                    };
                    // boot drivers: their start type could not be written back
                    if p.starts_with("service:") && matches!(now, Val::Text(t) if t.starts_with(['0', '1'])) {
                        return Err(fail(on, "boot driver".into()));
                    }
                }
                let good = |now: &Option<Val>| match (to, now) {
                    (Some(to), Some(now)) => meets(on, to, now),
                    (None, None) => true,
                    _ => false,
                };
                if good(&prev) && !stop {
                    return Ok(());
                }
                rec.undo.push(Undo::Set { on: on.clone(), made: self.first_new(on)?, prev });
                self.keep(rec)?;
                self.sys.write(on, to.as_ref()).map_err(|e| fail(on, e))?;
                if *stop && let Setting::Piece(p) = on && !matches!(to, Some(Val::Text(t)) if t.starts_with('4')) {
                    // refused by one that is already stopped, which is what was asked
                    _ = dh_optimizer::win::tool("sc.exe", &["stop", p.trim_start_matches("service:")]);
                }
                if !good(&read()?) {
                    return Err(say!("{}: o Windows não aceitou o valor.", "{}: Windows did not keep the value.", on));
                }
                said.0 += 1;
            }
            Step::Tree(key) => {
                if !self.sys.key_exists(key).map_err(|e| fail(key, e))? {
                    return Ok(());
                }
                let (keys, values) = tree(key).map_err(|e| Say::new(format!("{key}: {}.", e.pt), format!("{key}: {}.", e.en)))?;
                rec.undo.push(Undo::Tree { key: key.clone(), keys, values });
                self.keep(rec)?;
                self.sys.delete_tree(key).map_err(|e| fail(key, e))?;
                said.0 += 1;
            }
        }
        Ok(())
    }
    /// Topmost key that writing this value creates.
    fn first_new(&self, on: &Setting) -> Result<Option<String>, Say> {
        let Setting::Reg { key, .. } = on else { return Ok(None) };
        let (mut k, mut made) = (key.as_str(), None);
        while !self.sys.key_exists(k).map_err(Say::from)? {
            made = Some(k.to_string());
            let Some((up, _)) = k.rsplit_once('\\') else { break };
            k = up;
        }
        Ok(made)
    }

    /// Puts everything back, newest first. What fails stays in the record; returns what failed.
    fn restore(&self, rec: &mut Record) -> Vec<String> {
        let mut left = vec![];
        let mut bad = vec![];
        for u in std::mem::take(&mut rec.undo).into_iter().rev() {
            if let Err(e) = self.back(&u, rec) {
                bad.push(e);
                left.push(u);
            }
        }
        left.reverse();
        rec.undo = left;
        bad
    }
    fn back(&self, u: &Undo, rec: &Record) -> Result<(), String> {
        match u {
            Undo::Item(id) => {
                // another package that also asked for it inherits the undo
                let cat = dh_optimizer::catalog::catalog();
                let heir = lock(&self.data).packages.values().find(|o| o.pkg["id"] != rec.pkg["id"] && o.pkg["items"].as_array().into_iter().flatten().any(|it| matches!(model::step(it), Step::Item(i) if cat.shown_as(&i) == cat.shown_as(id)))).cloned();
                if let Some(mut h) = heir {
                    if !h.undo.contains(u) {
                        h.undo.push(u.clone());
                    }
                    return self.keep(&h).map_err(|e| e.en);
                }
                let e = (self.engine)();
                if !e.holds(id) {
                    return Ok(()); // already put back in the Optimizer
                }
                let out = e.undo(id)?;
                out.failed.first().map_or(Ok(()), |(on, why)| Err(format!("{on}: {why}")))
            }
            Undo::Set { on, prev, made } => {
                let same = || -> Result<bool, String> {
                    Ok(match (prev, self.sys.read(std::slice::from_ref(on)).remove(0)?) {
                        (None, None) => true,
                        (Some(a @ Val::Reg { .. }), Some(b)) => *a == b,
                        // "EnablePending" until Windows restarts
                        (Some(Val::Text(a)), Some(Val::Text(b))) if matches!(on, Setting::Piece(p) if p.starts_with("feature:")) && a.starts_with("Enable") => b.starts_with("Enable"),
                        (Some(a), Some(b)) => meets(on, a, &b),
                        // the service or task is gone: nothing to put back
                        (Some(Val::Text(_)), None) => true,
                        _ => false,
                    })
                };
                let service = matches!(on, Setting::Piece(p) if p.starts_with("service:"));
                // a service with the right start type may still have to be started
                if !same()? || service && self.sys.read(std::slice::from_ref(on)).remove(0)?.is_some() {
                    self.sys.write(on, prev.as_ref()).map_err(|e| format!("{on}: {e}"))?;
                }
                if !same()? {
                    return Err(format!("{on}: Windows did not keep the previous value"));
                }
                if let (Setting::Reg { key, .. }, Some(made)) = (on, made) {
                    let mut k = key.as_str();
                    while k.len() >= made.len() {
                        self.sys.drop_empty_key(k)?;
                        let Some((up, _)) = k.rsplit_once('\\') else { break };
                        k = up;
                    }
                }
                Ok(())
            }
            Undo::Tree { key, keys, values } => {
                use winreg::{RegValue, enums::*};
                let join = |at: &str| if at.is_empty() { key.clone() } else { format!("{key}\\{at}") };
                for k in keys {
                    hive(&join(k)).and_then(|(h, p)| h.create_subkey(p)).map_err(|e| format!("{key}: {e}"))?;
                }
                for v in values {
                    let kind = [REG_NONE, REG_SZ, REG_EXPAND_SZ, REG_BINARY, REG_DWORD, REG_DWORD_BIG_ENDIAN, REG_LINK, REG_MULTI_SZ, REG_RESOURCE_LIST, REG_FULL_RESOURCE_DESCRIPTOR, REG_RESOURCE_REQUIREMENTS_LIST, REG_QWORD];
                    let (Some(vtype), Ok(bytes)) = (kind.get(v.kind as usize), B64.decode(&v.data)) else { return Err(format!("{key}: damaged record")) };
                    let val = RegValue { vtype: vtype.clone(), bytes: bytes.into() };
                    hive(&join(&v.at)).and_then(|(h, p)| h.open_subkey_with_flags(p, KEY_SET_VALUE)?.set_raw_value(&v.name, &val)).map_err(|e| format!("{key}: {e}"))?;
                }
                Ok(())
            }
        }
    }

    pub fn uninstall(&self, id: &str) -> Result<Say, Say> {
        let _turn = self.turn()?;
        self.take_out(id)
    }
    fn take_out(&self, id: &str) -> Result<Say, Say> {
        let mut rec = self.record(id).ok_or_else(|| say!("O pacote não está instalado.", "The package is not installed."))?;
        if rec.is_ext() {
            match std::fs::remove_file(self.store_file(id)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            self.forget(id)?;
            return Ok(say!("Extensão removida, com os dados dela.", "Extension removed, with its data."));
        }
        let bad = self.restore(&mut rec);
        if bad.is_empty() {
            self.forget(id)?;
            if let Some(l) = import::lost_note(&rec.lost) {
                return Ok(Say::new(format!("Pacote removido. {}", l.pt), format!("Package removed. {}", l.en)));
            }
            return Ok(Say::new("Pacote removido: tudo voltou como estava antes dele.", "Package removed: everything is as it was before it."));
        }
        rec.problem = Some(bad.join("; "));
        self.keep(&rec)?;
        Err(say!("Uma parte não voltou ao que era: {}", "A part could not be put back: {}", bad.join("; ")))
    }
    /// Another version: the old one is taken out first, and comes back when the new one fails.
    pub fn update(&self, pkg: &Value, official: bool, source: Value) -> Result<Say, Say> {
        let _turn = self.turn()?;
        let id = pkg["id"].as_str().unwrap_or_default();
        let old = self.record(id).ok_or_else(|| say!("O pacote não está instalado.", "The package is not installed."))?;
        let p = self.inspect(pkg, official, Lang::Pt).map_err(|e| model::all(&e))?;
        if let Some(why) = p.not_for {
            return Err(say!("A nova versão não é para este PC: {}", "The new version is not for this PC: {}", why));
        }
        if old.is_ext() {
            return self.put(pkg, official, source, true);
        }
        self.take_out(id)?;
        self.put(pkg, official, source, false).map_err(|e| match self.put(&old.pkg, old.source["tier"] == "official", old.source.clone(), false) {
            Ok(_) => Say::new(format!("{} A versão anterior foi reinstalada.", e.pt), format!("{} The previous version was installed again.", e.en)),
            Err(b) => Say::new(format!("{} A versão anterior também não voltou: {}", e.pt, b.pt), format!("{} The previous version did not come back either: {}", e.en, b.en)),
        })
    }

    /// A preset with what is on in the Optimizer. Security items stay out.
    pub fn export(&self, name: &str, github: &str) -> Result<Value, Say> {
        let on = (self.engine)().status(false);
        let items: Vec<Value> = BUILTINS.iter().filter(|(id, b)| !b.security_related && (b.kind == "tweak" || b.reversible && b.package_use == "yes" && b.tweak_ids.is_none()) && on.get(&model::item_of(id)).is_some_and(|s| s.state == State::On)).map(|(id, b)| json!({ (if b.kind == "op" { "op" } else { "use" }): format!("darkhub:{id}") })).collect();
        if items.is_empty() {
            return Err(say!("Nenhum ajuste do DarkHub está aplicado neste PC ainda.", "No DarkHub tweak is applied on this PC yet."));
        }
        preset(name, github, items)
    }
}

/// A record from a file that any program could have written. Nothing in it counts as official, and it only undoes what
/// its package may change by the rules for everybody, or what the Optimizer itself could have changed. `None`: not a package.
fn checked(id: &str, mut r: Record) -> Option<Record> {
    if r.pkg["id"] != id {
        return None;
    }
    r.risk = model::check(&r.pkg, true).ok()?;
    if r.source["tier"].is_string() {
        r.source["tier"] = "community".into();
    }
    if r.is_ext() {
        r.undo.clear();
        return Some(r);
    }
    let alone = |it: &Value| {
        let mut p = r.pkg.clone();
        p["items"] = json!([it]);
        model::check(&p, false).is_ok()
    };
    let steps: Vec<Step> = r.pkg["items"].as_array().into_iter().flatten().filter(|it| alone(it)).map(model::step).collect();
    let cat = dh_optimizer::catalog::catalog();
    for u in std::mem::take(&mut r.undo) {
        let same = |s: &Step| match (&u, s) {
            (Undo::Set { on: a, .. }, Step::Set { on: b, .. }) => clash_key(a) == clash_key(b),
            (Undo::Tree { key: a, .. }, Step::Tree(b)) => model::canon(a) == model::canon(b),
            _ => false,
        };
        let good = match &u {
            Undo::Item(_) => true, // undone from the journal of the Optimizer, with its own rules
            Undo::Set { on, made, .. } => (cat.may_touch(on) || steps.iter().any(same)) && made.as_ref().is_none_or(|m| matches!(on, Setting::Reg { key, .. } if format!("{key}\\").starts_with(&format!("{m}\\")))),
            Undo::Tree { .. } => steps.iter().any(same),
        };
        if good {
            r.undo.push(u);
        } else {
            r.lost.push(match u {
                Undo::Set { on, .. } => on.to_string(),
                Undo::Tree { key, .. } => key,
                Undo::Item(id) => id,
            });
        }
    }
    Some(r)
}

/// The name and the author become the id, which only takes plain letters, digits and hyphens.
fn preset(name: &str, github: &str, items: Vec<Value>) -> Result<Value, Say> {
    let who: String = github.trim().trim_start_matches('@').chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(39).collect();
    if who.len() < 2 || who.starts_with('-') {
        return Err(say!("Escreva seu usuário do GitHub: ele faz parte do nome do pacote.", "Type your GitHub user name: it is part of the package name."));
    }
    let plain = |c: char| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'ê' | 'è' => 'e',
        'í' => 'i',
        'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ü' => 'u',
        'ç' => 'c',
        c if c.is_ascii_alphanumeric() => c,
        _ => '-',
    };
    let slug: String = name.to_lowercase().chars().map(plain).collect();
    let mut slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    slug.truncate(50);
    let slug = slug.trim_end_matches('-');
    let slug = if slug.len() < 2 { "meu-pc" } else { slug };
    let name: String = Some(name.trim().chars().take(60).collect::<String>()).filter(|n| n.chars().count() >= 2).unwrap_or("Meu PC".into());
    let p = json!({
        "$schema": "https://darkhub.ink/schema/v1.json", "schemaVersion": 1, "type": "preset", "id": format!("{}.{slug}", who.to_lowercase()), "version": "1.0.0",
        "name": { "pt-BR": name }, "description": { "pt-BR": "Ajustes do DarkHub aplicados neste PC, exportados pelo próprio DarkHub." }, "author": { "github": who }, "items": items,
    });
    model::check(&p, false).map_err(|e| model::all(&e))?;
    Ok(p)
}

/// Changes when a file of the folder does.
fn stamp(dir: &std::path::Path, deep: u8) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        if name.to_string_lossy().starts_with('.') || name == "node_modules" || name == "dist" {
            continue;
        }
        name.hash(&mut h);
        if let Ok(m) = e.metadata() {
            if m.is_dir() && deep < 8 { stamp(&e.path(), deep + 1).hash(&mut h) } else { (m.len(), m.modified().ok()).hash(&mut h) }
        }
    }
    h.finish()
}

fn canon_user(key: &str) -> bool {
    model::canon(key).starts_with("hkcu")
}
fn hive(key: &str) -> std::io::Result<(winreg::RegKey, &str)> {
    let (h, p) = key.split_once('\\').ok_or(std::io::ErrorKind::InvalidInput)?;
    Ok((winreg::RegKey::predef(if canon_user(h) { winreg::enums::HKEY_CURRENT_USER } else { winreg::enums::HKEY_LOCAL_MACHINE }), p))
}
/// Every key and value below, or an error: a key that cannot be put back is not deleted.
fn tree(key: &str) -> Result<(Vec<String>, Vec<TreeValue>), Say> {
    let (mut keys, mut values) = (vec![String::new()], vec![]);
    let mut i = 0;
    while let Some(at) = keys.get(i).cloned() {
        i += 1;
        let full = if at.is_empty() { key.to_string() } else { format!("{key}\\{at}") };
        let (h, p) = hive(&full)?;
        let k = h.open_subkey(p)?;
        for v in k.enum_values() {
            let (name, v) = v?;
            values.push(TreeValue { at: at.clone(), name, kind: v.vtype as u32, data: B64.encode(&v.bytes) });
        }
        for s in k.enum_keys() {
            let s = s?;
            keys.push(if at.is_empty() { s } else { format!("{at}\\{s}") });
        }
        if keys.len() + values.len() > TREE_MAX || values.iter().map(|v| v.data.len()).sum::<usize>() > 4 << 20 {
            return Err(say!("a chave tem coisas demais para guardar antes de apagar", "the key holds too much to keep before deleting it"));
        }
    }
    Ok((keys, values))
}
fn clash_key(on: &Setting) -> String {
    match on {
        Setting::Reg { key, name } => format!("{}\\\u{0}{}", model::canon(key), name.to_lowercase()),
        Setting::Piece(p) => p.to_lowercase(),
    }
}
fn clash(u: &Undo, s: &Step) -> bool {
    let key = clash_key;
    let below = |on: &Setting, tree: &str| matches!(on, Setting::Reg { key, .. } if format!("{}\\", model::canon(key)).starts_with(&format!("{}\\", model::canon(tree))));
    match (u, s) {
        (Undo::Set { on: a, .. }, Step::Set { on: b, .. }) => key(a) == key(b),
        (Undo::Set { on, .. }, Step::Tree(t)) => below(on, t),
        (Undo::Tree { key: t, .. }, Step::Set { on, .. }) => below(on, t),
        (Undo::Tree { key: a, .. }, Step::Tree(b)) => {
            let (a, b) = (format!("{}\\", model::canon(a)), format!("{}\\", model::canon(b)));
            a.starts_with(&b) || b.starts_with(&a)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::test_pkg;
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    /// Reads and writes the real registry, but only below a key of its own; anything else is a failure of the test.
    struct Own(String);
    impl Own {
        fn check(&self, k: &str) {
            assert!(k.starts_with(&self.0), "{k} is outside the test key");
        }
    }
    impl Sys for Own {
        fn read(&self, on: &[Setting]) -> Vec<dh_optimizer::engine::Read> {
            dh_optimizer::win::Win.read(on)
        }
        fn write(&self, on: &Setting, to: Option<&Val>) -> Result<(), String> {
            let Setting::Reg { key, name } = on else { panic!("not in a test") };
            self.check(key);
            if name == "refused" { Err("no".into()) } else { dh_optimizer::win::Win.write(on, to) }
        }
        fn key_exists(&self, key: &str) -> Result<bool, String> {
            dh_optimizer::win::Win.key_exists(key)
        }
        fn drop_empty_key(&self, key: &str) -> Result<(), String> {
            self.check(key);
            dh_optimizer::win::Win.drop_empty_key(key)
        }
        fn delete_tree(&self, key: &str) -> Result<(), String> {
            self.check(key);
            dh_optimizer::win::Win.delete_tree(key)
        }
        fn live(&self, _: &str) -> Result<(), String> {
            panic!("not in a test")
        }
        fn facts(&self) -> dh_optimizer::catalog::Facts {
            Default::default()
        }
        fn elevated(&self) -> bool {
            false
        }
    }
    pub fn test_hub(n: &str) -> (Arc<Hub>, String) {
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("dh-hub-{n}-{pid}"));
        _ = std::fs::remove_dir_all(&dir);
        let key = format!(r"HKCU\Software\DarkHubNativeTest{pid}\{n}");
        (Arc::new(Hub::open(dir.clone(), dir, Box::new(Own(key.clone())), || panic!("the Optimizer is not for tests"))), key)
    }

    /// The window reads the list on its way: a disk that takes its time does not hold it.
    #[test]
    fn the_list_is_free_while_it_is_written() {
        let (h, _) = test_hub("slowdisk");
        let slow = lock(&h.disk);
        let me = h.clone();
        let w = std::thread::spawn(move || me.keep(&Record { pkg: json!({ "id": "a" }), risk: Default::default(), at: String::new(), source: json!({}), undo: vec![], problem: None, lost: vec![] }).is_ok());
        assert!((0..400).any(|_| h.data.try_lock().is_ok_and(|d| d.packages.contains_key("a")) || { std::thread::sleep(std::time::Duration::from_millis(5)); false }));
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(h.data.try_lock().is_ok() && !w.is_finished());
        drop(slow);
        assert!(w.join().unwrap() && h.safe.join("installed.json").is_file());
        std::fs::remove_dir_all(&h.dir).unwrap();
    }
    #[test]
    fn install_and_remove_put_everything_back() {
        let (h, key) = test_hub("undo");
        let root = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&key[5..]).unwrap().0;
        root.set_value("a", &"before").unwrap();
        root.set_value("gone", &7u32).unwrap();
        let t = root.create_subkey(r"tree\below").unwrap().0;
        t.set_value("", &"default").unwrap();
        t.set_value("n", &9u64).unwrap();
        let reg = |name: &str, ty: &str, v: Value| json!({ "registry": { "path": key, "name": name, "type": ty, "value": v } });
        let mut items = vec![
            reg("a", "expandString", json!("%x%")),
            json!({ "registry": { "path": key, "name": "gone", "delete": true } }),
            json!({ "registry": { "path": format!("{key}\\new\\deep"), "name": "m", "type": "multiString", "value": ["1", "2"] } }),
            json!({ "registry": { "path": format!("{key}\\tree"), "deleteKey": true } }),
            json!({ "registry": { "path": key, "name": "skip", "type": "dword", "value": 1 }, "if": { "os.build": 1 } }),
        ];
        let p = h.inspect(&test_pkg(json!(items)), false, Lang::En).unwrap_or_else(|e| panic!("{}", model::all(&e).en));
        assert_eq!((p.rows.len(), p.skipped.len(), p.rows[0].current.as_deref(), p.rows[2].current.is_none()), (4, 1, Some("before"), true));

        // fails in the middle: nothing stays
        items.push(reg("refused", "dword", json!(1)));
        let e = h.install(&test_pkg(json!(items)), false, Value::Null, false).unwrap_err();
        assert!(e.pt.ends_with("Nada ficou mudado."), "{}", e.pt);
        let whole = || {
            assert_eq!(root.get_value::<String, _>("a").unwrap(), "before");
            assert_eq!(root.get_value::<u32, _>("gone").unwrap(), 7);
            assert_eq!((t.get_value::<String, _>("").is_err(), root.open_subkey("new").is_err()), (true, true), "the old handle belongs to the deleted key");
            let t = root.open_subkey(r"tree\below").unwrap();
            assert_eq!((t.get_value::<String, _>("").unwrap(), t.get_value::<u64, _>("n").unwrap()), ("default".into(), 9));
        };
        whole();
        assert!(h.list().is_empty());

        items.pop();
        let pkg = test_pkg(json!(items));
        let m = h.install(&pkg, false, Value::Null, false).unwrap();
        assert_eq!(m.en, "Installed. Changes: 4. Skipped because they do not apply to this PC: 1.");
        assert_eq!(root.open_subkey(r"new\deep").unwrap().get_value::<Vec<String>, _>("m").unwrap(), ["1", "2"]);
        assert!(root.open_subkey("tree").is_err() && root.get_value::<u32, _>("gone").is_err());
        assert!(h.install(&pkg, false, Value::Null, false).is_err(), "twice");
        // another package on the same value, also through the parent key
        let mut other = test_pkg(json!([{ "registry": { "path": key.to_uppercase().replace("HKCU", "HKCU"), "name": "A", "type": "dword", "value": 1 } }]));
        other["id"] = "eu.outro".into();
        assert!(h.install(&other, false, Value::Null, false).unwrap_err().en.contains("Conflict"));

        // the record survives a restart of the app
        let h = Hub::open(h.dir.clone(), h.dir.clone(), Box::new(Own(key.clone())), || panic!());
        assert_eq!(h.list().len(), 1);
        // a new version that fails brings the old one back
        let mut next = test_pkg(json!([reg("a", "dword", json!(3)), reg("refused", "dword", json!(1))]));
        next["version"] = "2.0.0".into();
        assert!(h.update(&next, false, Value::Null).unwrap_err().en.ends_with("The previous version was installed again."));
        assert_eq!(h.record("eu.teste").unwrap().pkg["version"], "1.0.0");
        h.uninstall("eu.teste").unwrap();
        whole();
        assert!(h.list().is_empty());
        _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(format!(r"Software\DarkHubNativeTest{}", std::process::id()));
        std::fs::remove_dir_all(&h.dir).unwrap();
    }

    /// Only a change that is running keeps the others waiting, and not one that died in the middle.
    #[test]
    fn a_change_that_died_does_not_block_the_next() {
        let (h, _) = test_hub("turn");
        let none = || h.update(&super::model::test_pkg(serde_json::json!([])), false, Value::Null).unwrap_err().en;
        let going = h.turn().unwrap();
        assert!(none().contains("Another installation"));
        drop(going);
        std::thread::scope(|s| _ = s.spawn(|| {
            let _turn = h.turn.lock();
            panic!("in the middle of a change");
        }).join());
        assert!(h.turn.is_poisoned() && none().contains("not installed"));
        _ = std::fs::remove_dir_all(&h.dir);
    }

    #[test]
    fn extension_from_a_folder() {
        let (h, _) = test_hub("dev");
        let f = h.dir.join("src");
        std::fs::create_dir_all(&f).unwrap();
        let write = |perms: &str| std::fs::write(f.join("darkhub-extension.json"), format!(r#"{{"id":"eu.dev","version":"1.0.0","name":"Dev","author":{{"github":"eu"}},"permissions":{perms},"contributes":{{"pages":[{{"id":"main","title":"Main","entry":"index.html"}}]}}}}"#)).unwrap();
        write("[]");
        let folder = f.display().to_string();
        assert!(h.dev_load(&folder, true).is_err() && lock(&h.dev).is_empty(), "no page");
        std::fs::write(f.join("index.html"), "<p>1</p>").unwrap();
        h.dev_load(&folder, true).unwrap_or_else(|e| panic!("{}", e.en));
        let a = stamp(&f, 0);
        std::fs::write(f.join("index.html"), "<p>two</p>").unwrap();
        assert_ne!(a, stamp(&f, 0));
        h.dev_load(&folder, false).unwrap_or_else(|e| panic!("{}", e.en));
        assert_eq!(h.record("eu.dev").unwrap().pkg["files"]["index.html"], "<p>two</p>");
        write(r#"["clipboard"]"#);
        assert!(h.dev_load(&folder, false).is_err(), "asks for more, nobody approves");
        assert_eq!(h.record("eu.dev").unwrap().pkg["permissions"], json!([]));
        assert!(lock(&h.dev)[&folder].is_some());
        assert_eq!(Hub::open(h.dir.clone(), h.dir.clone(), Box::new(Own(String::new())), || panic!()).dev.lock().unwrap().len(), 1);
        h.dev_drop(&folder).unwrap_or_else(|e| panic!("{}", e.en));
        std::fs::remove_dir_all(&h.dir).unwrap();
    }

    /// The list leaves the files of the person once, and brings nothing that its packages could not have done.
    #[test]
    fn the_list_moves_to_the_folder_of_administrators_once() {
        let (h, key) = test_hub("moved");
        let safe = h.dir.join("safe");
        std::fs::create_dir_all(&safe).unwrap();
        let set = |key: &str, name: &str| json!({ "Set": { "on": Setting::Reg { key: key.into(), name: name.into() }, "prev": null, "made": null } });
        let reg = |name: &str| json!({ "registry": { "path": key, "name": name, "type": "dword", "value": 1 } });
        let mut other = test_pkg(json!([reg("b")]));
        other["id"] = "eu.falso".into();
        let list = json!({ "packages": {
            "eu.teste": { "pkg": test_pkg(json!([reg("a")])), "risk": "low", "at": "2026-01-01T00:00:00Z", "source": { "hub": "https://hub.darkhub.ink", "tier": "official" },
                "undo": [set(&key.to_uppercase(), "A"), set(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run", "bad"), { "Tree": { "key": r"HKLM\SOFTWARE\Classes", "keys": [""], "values": [] } }] },
            "eu.outro": { "pkg": other, "risk": "low", "at": "" },
            "eu.falso": { "pkg": { "id": "eu.falso" }, "risk": "low", "at": "" },
        } });
        std::fs::write(h.dir.join("installed.json"), list.to_string()).unwrap();
        std::fs::write(h.dir.join("dev.json"), r#"["C:\\nobody-approved"]"#).unwrap();
        let open = || Hub::open(h.dir.clone(), safe.clone(), Box::new(Own(key.clone())), || panic!());
        for turn in 0..2 {
            let n = open();
            let all = n.list();
            assert_eq!((all.len(), n.broken, lock(&n.dev).len()), (1, turn == 0, 0));
            assert_eq!((all[0].source["tier"].as_str(), all[0].undo.len(), all[0].lost.len()), (Some("community"), 1, 2), "never official");
            // what appears there later is not read
            std::fs::write(h.dir.join("installed.json"), r#"{"packages":{}}"#).unwrap();
        }
        assert!(h.dir.join("installed.old.json").is_file());
        std::fs::remove_dir_all(&h.dir).unwrap();
    }

    /// A list that another program holds is not an empty list: it keeps how to undo every package.
    #[test]
    fn a_list_that_cannot_be_read_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let (h, key) = test_hub("held");
        let f = h.dir.join("installed.json");
        let p = |id: &str| {
            let mut p = test_pkg(json!([{ "registry": { "path": key, "name": id, "type": "dword", "value": 1 } }]));
            p["id"] = format!("eu.{id}").into();
            p
        };
        h.install(&p("um"), false, Value::Null, false).unwrap_or_else(|e| panic!("{}", e.en));
        let was = std::fs::read(&f).unwrap();
        let open = || Hub::open(h.dir.clone(), h.dir.clone(), Box::new(Own(key.clone())), || panic!());
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let n = open();
        drop(held);
        assert!(n.unread && !n.broken && n.install(&p("dois"), false, Value::Null, false).is_err() && n.list().is_empty());
        assert_eq!(std::fs::read(&f).unwrap(), was);
        let n = open();
        assert!(!n.unread && n.list().len() == 1);
        n.uninstall("eu.um").unwrap_or_else(|e| panic!("{}", e.en));
        std::fs::remove_dir_all(&h.dir).unwrap();
        _ = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey_all(&key[5..]);
    }

    #[test]
    fn this_pc_and_presets() {
        let hw = hardware();
        println!("{hw:?}");
        assert!(hw.os_build > 19000 && hw.ram_gb >= 4 && hw.cpu_vendor.is_some());
        let p = preset("Meu Setup É ótimo!", "@Pokeralho", vec![json!({ "use": "darkhub:tweak:disableTelemetry" })]).unwrap_or_else(|e| panic!("{}", e.en));
        assert_eq!(p["id"], "pokeralho.meu-setup-e-otimo");
        assert_eq!(preset("", "eu", vec![json!({ "use": "darkhub:tweak:disableTelemetry" })]).unwrap()["id"], "eu.meu-pc");
        assert!(preset("x", "?", vec![]).is_err());
    }

    /// The real state of the Optimizer on this PC, read only.
    #[test]
    fn previews_of_what_ships() {
        let dir = std::env::temp_dir().join(format!("dh-hub-ro-{}", std::process::id()));
        let h = Hub::open(dir.clone(), dir, Box::new(dh_optimizer::win::Win), || {
            static E: LazyLock<Engine> = LazyLock::new(|| Engine::new(dh_optimizer::catalog::catalog(), Box::new(dh_optimizer::win::Win), std::env::temp_dir().join(format!("dh-hub-ro-{}.json", std::process::id()))));
            &E
        });
        for (id, s) in SHIPPED {
            let p = h.inspect(&model::parse(s).unwrap(), false, Lang::Pt).unwrap_or_else(|e| panic!("{}", model::all(&e).en));
            println!("{id} {:?}", p.not_for);
            for r in &p.rows {
                println!("  {} | {} | {:?} -> {} done {} missing {}", r.group, r.title, r.current, r.target, r.done, r.missing);
                assert!(!r.title.is_empty() && !r.title.contains("optimizer:"), "{}", r.title);
            }
        }
    }
}
#[cfg(test)]
pub use tests::test_hub;
