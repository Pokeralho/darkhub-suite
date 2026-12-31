//! The page: what is in the PC, what is newer, copies and the way back, and the camera. One search, which starts by
//! itself, and one change at a time.
mod cam;
mod pc;
mod saved;
mod updates;
mod window;

use super::areas::Kind;
use super::install::{BEGUN, NO_POINT, NO_ROOM, NOT_FOR_DEVICE, Options, Outcome, UNCHANGED, install};
use super::plan::*;
use super::search::{self, News, Search, Seen};
use super::store::{Choices, Entry, Last};
use super::{CANCELLED, Status, camera, devices, left_on, reboot_pending, repair};
use dh_core::Cx;
use dh_core::i18n::{I18n, Lang};
use dh_core::nav;
use dh_core::proc::Busy;
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use dh_core::work::Stream;
use eframe::egui::{self, Color32, Ui};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use window::Window;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Tab {
    #[default]
    Pc,
    Updates,
    Saved,
    Camera,
}

/// How each item of the installation is going.
#[derive(Default)]
struct Live {
    items: HashMap<String, (Status, String)>,
    log: Vec<String>,
}

/// A change that is not an installation, once it is done.
enum Did {
    /// The device uses another driver; `true`: from the next start of Windows on.
    Changed(bool),
    TurnedOn,
    Restarted,
    /// The window of NVIDIA for this version is open.
    GoingBack(String),
    UpdateFromZero,
    UpdateOffAgain,
    Exported(PathBuf, Vec<String>),
    Restored(Vec<Entry>),
    /// A package of NVIDIA was deleted.
    Forgotten,
    /// What is not in the way of the camera any more.
    Camera(Vec<camera::Issue>),
    CameraBack,
}
enum Done {
    Install(Result<Outcome, String>),
    Small(Tab, Result<Did, String>),
}

/// What a click asks for, done after the drawing.
enum Act {
    /// `true`: Windows Update may be switched on for it.
    Look(bool),
    Ask(Vec<Item>),
    Install(Vec<Item>),
    Ignore(String),
    ShowIgnored,
    Open(Window),
    /// A part of the PC, and the device that is open in it.
    Area(Option<Kind>, Option<String>),
    Tab(Tab),
    /// The words say what must not be interrupted.
    Change(Busy, Box<dyn FnOnce() -> Result<Did, String> + Send>),
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    area: Option<Kind>,
    device: Option<String>,
    /// What `open_tab` asked for and still has to wait for an answer.
    wish: Option<String>,
    /// `DarkHub --drivers`, which DarkOS opens on its first logon: what has no driver is installed without questions, as
    /// soon as there is internet. When to try again.
    setup: Option<Instant>,

    seen: Arc<Seen>,
    s: Search,
    look: Stream<News>,
    /// The first search of this opening of DarkHub was started.
    began: bool,
    /// When the last one was.
    asked: Option<Instant>,
    /// A change interrupted it: it starts again afterwards.
    resume: bool,
    /// Another page was on the screen meanwhile.
    away: bool,
    last: Job<(Last, Choices)>,
    /// When the last whole search ended, Unix ms. 0: never.
    at: i64,
    /// The person said that Windows Update may be switched on for a while.
    unlocked: bool,
    choices: Choices,
    /// Rows whose check is not how it comes.
    flipped: HashSet<String>,

    window: Option<Window>,
    how: How,
    work: Job<Done>,
    /// `work` is an installation, of these.
    installing: bool,
    items: Vec<Item>,
    live: Arc<Mutex<Live>>,
    cancel: Arc<AtomicBool>,
    outcome: Option<Result<Outcome, String>>,
    said: Option<(Tab, Result<Did, String>)>,
    /// Of how many copies, how many are done.
    steps: (Arc<AtomicUsize>, usize),

    /// Windows Update is on only because DarkHub could not turn it off again.
    left_on: bool,
    /// Windows Update was repaired, and services that were off are on since then.
    undoable: bool,
    now: Job<Now>,
    read: Option<Instant>,
    focused: bool,
    saved: saved::Saved,
    camera: cam::Camera,
    updates: updates::Updates,
}

/// Between two searches of a PC that has no internet yet.
const RETRY: Duration = Duration::from_secs(20);
/// After this long, coming back to the page looks for drivers again.
const OLD: Duration = Duration::from_secs(6 * 3600);

/// What the PC says after something changed, maybe outside DarkHub.
struct Now {
    devices: Vec<Device>,
    reboot: bool,
    left_on: bool,
    undoable: bool,
}

// ---- words

pub(super) fn count(n: usize, one: &str, more: &str) -> String {
    if n == 1 { one.into() } else { format!("{n} {more}") }
}
fn drivers(t: &I18n, n: usize) -> String {
    count(n, t.tx("1 driver", "1 driver"), t.tx("drivers", "drivers"))
}
/// "1 dez 2026", out of "2026-12-01".
fn date(t: &I18n, iso: &str) -> String {
    use chrono::Datelike;
    const PT: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];
    const EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let months = if t.lang == Lang::Pt { PT } else { EN };
    chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d").map_or(String::new(), |d| format!("{} {} {}", d.day(), months[d.month0() as usize], d.year()))
}
/// "hoje às 14:20", "ontem às 9:05", "1 dez 2026".
fn when(t: &I18n, ms: i64) -> String {
    let Some(d) = chrono::DateTime::from_timestamp_millis(ms).map(|d| d.with_timezone(&chrono::Local)) else { return String::new() };
    let (hour, days) = (d.format("%H:%M"), (chrono::Local::now().date_naive() - d.date_naive()).num_days());
    match days {
        0 => format!("{} {hour}", t.tx("hoje às", "today at")),
        1 => format!("{} {hour}", t.tx("ontem às", "yesterday at")),
        _ => date(t, &d.format("%Y-%m-%d").to_string()),
    }
}
fn status(t: &I18n, s: Status) -> (String, Color32) {
    let (text, c) = match s {
        Status::Queued => (t.tx("na fila", "waiting"), P.muted),
        Status::Downloading(d, all) => {
            let (word, n) = (t.tx("baixando", "downloading"), t.bytes(d as f64));
            return (match all {
                Some(all) if all > 0 => format!("{n} {} {} · {}%", t.tx("de", "of"), t.bytes(all as f64), d * 100 / all),
                // Windows Update does not say how much
                _ if d == 0 => word.into(),
                _ => format!("{word} {n}"),
            }, P.soft);
        }
        Status::Checking => (t.tx("conferindo a assinatura", "checking the signature"), P.soft),
        Status::Installing => (t.tx("instalando", "installing"), P.soft),
        Status::Done => (t.tx("instalado", "installed"), P.ok),
        Status::Reboot => (t.tx("instalado, falta reiniciar", "installed, restart needed"), P.warn),
        Status::Kept => (t.tx("o Windows manteve o driver atual", "Windows kept the current driver"), P.soft),
        Status::Gone => (t.tx("o Windows Update não oferece mais este item", "Windows Update no longer offers this item"), P.soft),
        Status::Failed => (t.tx("falhou", "failed"), P.bad),
        Status::Opened => (t.tx("termine na janela que abriu", "finish in the window that opened"), P.warn),
    };
    (text.into(), c)
}
/// A failure in words, with the code of Windows after them. All that Windows said is in the log.
fn why(t: &I18n, e: &str) -> String {
    let e = e.trim();
    if let Some(n) = e.strip_prefix(NO_ROOM).and_then(|n| n.parse::<f64>().ok()) {
        return t.tx("Falta espaço no disco. É preciso ter {n} livres.", "Not enough space on the disk. {n} must be free.").replace("{n}", &t.bytes(n));
    }
    if let Some(e) = e.strip_prefix(NO_POINT) {
        return t.tx("O ponto de restauração não pôde ser criado: {e}. Para instalar sem ele, desligue essa opção antes de instalar.", "The restore point could not be made: {e}. To install without it, turn that option off before installing.").replace("{e}", e.trim_end_matches('.'));
    }
    match e {
        CANCELLED => t.tx("Cancelado. Nada foi instalado.", "Cancelled. Nothing was installed.").into(),
        NOT_FOR_DEVICE => t.tx("Este pacote não serviu para o dispositivo.", "This package did not fit the device.").into(),
        UNCHANGED => t.tx("O instalador terminou, mas a versão do driver não mudou.", "The installer finished, but the version of the driver did not change.").into(),
        "--" => t.tx("Não deu certo, e o Windows não disse o motivo.", "It did not work, and Windows did not say why.").into(),
        _ => match hint(e) {
            Some((code, "denied")) => format!("{} ({code})", t.tx("O Windows negou o acesso. Um antivírus ou uma política pode estar no caminho.", "Windows denied the access. An antivirus or a policy may be in the way.")),
            Some((code, h)) => format!("{} ({code})", t.t(&format!("drvx.wuHint.{h}"))),
            None => e.into(),
        },
    }
}
fn reason(t: &I18n, d: &Device) -> String {
    let code = |s: &str| s.replace("{c}", &d.code.to_string());
    match d.reason {
        Some(Reason::NoDriver) => code(t.tx("Sem driver (código {c})", "No driver (code {c})")),
        Some(Reason::Error) => code(t.tx("Com erro (código {c})", "Failing (code {c})")),
        Some(Reason::Generic) => t.tx("No driver genérico da Microsoft", "On Microsoft's generic driver").into(),
        Some(Reason::Restart) => t.tx("Esperando o PC reiniciar", "Waiting for a restart").into(),
        None if d.code == 22 => t.tx("Desligado", "Turned off").into(),
        None => String::new(),
    }
}
fn source(t: &I18n, s: Source) -> &str {
    match s {
        Source::Update => "Windows Update",
        Source::Catalog => t.tx("Catálogo da Microsoft", "Microsoft catalogue"),
        Source::Maker(v) => v.name(),
    }
}
/// "621.47 → 630.00"
fn versions(from: &str, to: &str) -> String {
    match (from.is_empty(), to.is_empty()) {
        (false, false) if from != to => format!("{from} → {to}"),
        (_, false) => to.into(),
        _ => from.into(),
    }
}
/// What an item brings. Some only have a name, and the firmware of a device has another version than its driver.
fn brings(i: &Item) -> String {
    if i.firmware || i.version.is_empty() { i.title.clone() } else { versions(&i.installed, &i.version) }
}
/// The parts that are there, on one line.
fn line<'a>(l: impl IntoIterator<Item = &'a str>) -> String {
    l.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// What the first logon installs without asking: whatever a device is missing, and NVIDIA's own package over the older one of
/// Windows Update.
fn first_items(s: &Search) -> Vec<Item> {
    s.items.iter().filter(|i| i.wanted() && (i.recommended || i.source == Source::Maker(Vendor::Nvidia))).cloned().collect()
}

/// A line with a large icon in it: the rest is centred on `tall`, not on the height of a button.
fn head<R>(ui: &mut Ui, tall: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), tall), egui::Layout::left_to_right(egui::Align::Center), add).inner
}

impl Page {
    fn search(&mut self, ctx: &egui::Context, unlock: bool) {
        self.unlocked |= unlock;
        self.asked = Some(Instant::now());
        if !std::mem::replace(&mut self.began, true) {
            self.last.start(ctx, || (Last::load(), Choices::load()));
        }
        self.s.again();
        let force = self.unlocked;
        self.look.start(ctx, move |out| {
            // closing now would leave Windows Update on until the next start
            let _busy = force.then(|| Busy::new("a busca no Windows Update, que está ligado só para isso", "the Windows Update search, which is on only for this"));
            search::run(out, force);
        });
    }
    /// The person wants to go on without what did not answer yet.
    fn stop(&mut self) {
        self.look.stop();
        self.s.end();
    }
    /// A change does not wait for the search, which starts again after it.
    fn pause(&mut self) {
        if self.look.running() {
            self.stop();
            self.resume = true;
        }
    }
    fn busy(&self) -> bool {
        self.work.running()
    }

    fn install(&mut self, ctx: &egui::Context, items: Vec<Item>, restore: bool) {
        self.pause();
        let o = Options { restore, how: self.how, unlock: self.unlocked };
        (self.outcome, self.said, self.tab, self.installing) = (None, None, Tab::Updates, true);
        self.live = Default::default();
        self.cancel = Default::default();
        self.items = items.clone();
        let (s, live, cancel, c) = (self.s.clone(), self.live.clone(), self.cancel.clone(), ctx.clone());
        self.work.start(ctx, move || {
            // closing in the middle of a driver change can leave a device without one
            let _busy = Busy::new("a instalação de um driver", "a driver installation");
            let emit = |id: &str, st: Status, d: &str| {
                let mut l = live.lock().unwrap_or_else(|e| e.into_inner());
                let same = l.items.get(id).is_some_and(|o| std::mem::discriminant(&o.0) == std::mem::discriminant(&st));
                if !same || !d.is_empty() {
                    let title = items.iter().find(|i| i.id == id).map_or(id, |i| &i.title);
                    let line = format!("{}  {title}  {}  {d}", chrono::Local::now().format("%H:%M:%S"), format!("{st:?}").split('(').next().unwrap_or(""));
                    l.log.push(line);
                }
                l.items.insert(id.into(), (st, d.into()));
                drop(l);
                c.request_repaint_after_for(Duration::from_millis(100), egui::ViewportId::ROOT);
            };
            let r = install(&s, &items, o, &cancel, &emit);
            if let Ok(o) = &r {
                // the next opening begins with the last list
                let mut l = Last::load();
                l.items.retain(|i| !o.done.contains(&i.id));
                l.save();
            }
            let done: Vec<String> = r.iter().flat_map(|o| items.iter().filter(|i| o.done.contains(&i.id))).map(|i| line([i.device.as_str(), &i.version])).collect();
            if !done.is_empty() {
                dh_core::activity::add("driver", &format!("Drivers: {}", done.len()), &done.join(", "));
            }
            Done::Install(r)
        });
    }
    fn change(&mut self, ctx: &egui::Context, busy: Busy, f: Box<dyn FnOnce() -> Result<Did, String> + Send>) {
        self.pause();
        let tab = self.tab;
        (self.said, self.outcome) = (None, None); // the answer to this one takes their place
        self.work.start(ctx, move || {
            let _busy = busy;
            Done::Small(tab, f())
        });
    }
    fn act(&mut self, ctx: &egui::Context, a: Act) {
        match a {
            Act::Look(unlock) => {
                (self.said, self.outcome) = (None, None);
                self.search(ctx, unlock);
            }
            Act::Ask(items) => {
                self.how = How::default();
                self.window = Some(Window::Install(items));
            }
            Act::Install(items) => self.install(ctx, items, self.choices.restore),
            Act::Ignore(key) => {
                if !self.choices.ignored.contains(&key) {
                    self.choices.ignored.push(key);
                }
                self.choose();
            }
            Act::ShowIgnored => {
                self.choices.ignored.clear();
                self.choose();
            }
            Act::Open(w) => self.window = Some(w),
            Act::Area(a, d) => (self.tab, self.area, self.device) = (Tab::Pc, a, d),
            Act::Tab(tab) => {
                self.tab = tab;
                if !self.installing {
                    self.outcome = None;
                }
            }
            Act::Change(busy, f) => self.change(ctx, busy, f),
        }
    }
    fn choose(&mut self) {
        self.choices.save();
        self.seen.set(&self.s, &self.choices);
    }

    fn look_again(&mut self, ctx: &egui::Context) {
        self.read = Some(Instant::now());
        self.now.start(ctx, || Now { devices: devices(), reboot: reboot_pending(), left_on: left_on(), undoable: repair::undoable() });
    }
    fn changed(&mut self, n: Now) {
        self.s.changed(n.devices, n.reboot, []);
        (self.left_on, self.undoable) = (n.left_on, n.undoable);
        if !self.s.incomplete() {
            self.seen.set(&self.s, &self.choices);
        }
    }
    /// After a change: how the PC is now, or the whole search when the change interrupted it.
    fn go_on(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.resume) { self.search(ctx, false) } else { self.look_again(ctx) }
    }

    /// What the threads have to say.
    fn hear(&mut self, ctx: &egui::Context) {
        if let Some(Ok((l, c))) = self.last.poll() {
            (self.at, self.choices) = (l.at, c);
            self.s.before(l.items);
        }
        let was = self.look.running();
        for n in self.look.poll() {
            self.s.take(n);
        }
        if was && !self.look.running() {
            self.s.end();
            if self.look.died() {
                self.s.catalog_error.get_or_insert("--".into()); // what was found stays, and is not taken for all there is
            } else {
                self.at = chrono::Utc::now().timestamp_millis();
                Last { at: self.at, items: self.s.items.clone() }.save();
            }
            self.look_again(ctx);
        }
        match self.work.poll() {
            None => {}
            Some(Ok(Done::Install(r))) => {
                if let Ok(o) = &r {
                    self.s.changed(o.devices.clone(), o.reboot, o.done.iter().cloned());
                    self.seen.set(&self.s, &self.choices);
                    self.saved.stale = true;
                }
                (self.outcome, self.installing) = (Some(r), false);
                self.go_on(ctx);
            }
            Some(Ok(Done::Small(tab, r))) => {
                (self.saved.stale, self.steps.1) = (true, 0);
                self.camera.again(ctx);
                self.resume |= matches!(r, Ok(Did::UpdateFromZero));
                self.go_on(ctx);
                self.said = Some((tab, r));
            }
            // the thread died: whatever it was, it did not end well
            Some(Err(())) => {
                if self.installing {
                    self.outcome = Some(Err("--".into()));
                } else {
                    self.said = Some((self.tab, Err("--".into())));
                }
                (self.installing, self.steps.1, self.saved.stale) = (false, 0, true);
                self.camera.again(ctx);
                self.go_on(ctx);
            }
        }
        if let Some(Ok(n)) = self.now.poll() {
            self.changed(n);
        }
        self.saved.hear(ctx);
        // the person is back: a driver may have been installed with the maker's own window, or something plugged in
        let focused = ctx.input(|i| i.focused);
        let back = std::mem::take(&mut self.away) | (focused && !self.focused);
        self.focused = focused;
        if back && !self.look.running() && !self.busy() && !self.now.running() {
            if self.asked.is_some_and(|a| a.elapsed() > OLD) {
                self.search(ctx, false);
            } else if self.read.is_some_and(|r| r.elapsed() > Duration::from_secs(5)) {
                self.look_again(ctx);
            }
        }
    }

    /// The first logon: once a search ends, what it found is installed. Without an answer it asks again until there is one.
    fn first_setup(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(next) = self.setup else { return };
        if !self.began || self.look.running() || self.busy() {
            return;
        }
        let items = first_items(&self.s);
        if !items.is_empty() {
            (self.setup, self.how) = (None, How::default());
            self.install(ctx, items, false); // what is new has nothing to go back to
        } else if self.s.missing() == 0 || self.answers(t).iter().any(|a| a.1.heard()) {
            self.setup = None; // the list says what is left
        } else if let Some(wait) = next.checked_duration_since(Instant::now()) {
            ctx.request_repaint_after(wait);
        } else {
            self.setup = Some(Instant::now() + RETRY);
            self.search(ctx, false);
        }
    }

    /// The line under the name of the page.
    fn status(&self, t: &I18n) -> String {
        let s = &self.s;
        if self.busy() {
            return if self.installing { t.tx("Instalando drivers. Não desligue o PC.", "Installing drivers. Do not turn the PC off.") } else { t.tx("Trabalhando. Não feche o DarkHub.", "Working. Do not close DarkHub.") }.into();
        }
        if self.look.running() {
            return if s.devices.is_empty() { t.tx("Lendo os dispositivos do PC", "Reading the devices of the PC") } else { t.tx("Procurando drivers mais novos", "Looking for newer drivers") }.into();
        }
        let missing = match s.missing() {
            0 => String::new(),
            n => count(n, t.tx("1 dispositivo sem driver", "1 device without a driver"), t.tx("dispositivos sem driver", "devices without a driver")),
        };
        let news = match s.asks(&self.choices) {
            0 if s.incomplete() => t.tx("Busca interrompida", "Search stopped").into(),
            0 if !self.answers(t).iter().any(|a| a.1.heard()) => t.tx("Nenhuma fonte respondeu", "No source answered").into(),
            0 if missing.is_empty() => t.tx("Nenhum driver mais novo", "No newer driver").into(),
            0 => String::new(),
            n => count(n, t.tx("1 driver mais novo", "1 newer driver"), t.tx("drivers mais novos", "newer drivers")),
        };
        let at = if self.at > 0 { format!("{} {}", t.tx("verificado", "checked"), when(t, self.at)) } else { String::new() };
        line([missing.as_str(), &news, &at])
    }

    /// How the last change of this part went.
    fn said(&mut self, ui: &mut Ui, t: &I18n, tab: Tab) {
        let Some((at, r)) = &self.said else { return };
        if *at != tab {
            return;
        }
        let (mut folder, mut c) = (None, P.ok);
        let text = match r {
            Err(e) if e == CANCELLED => {
                c = P.soft; // only the copy can be stopped halfway
                t.tx("Cancelado. A cópia não foi feita.", "Cancelled. The copy was not made.").into()
            }
            Err(e) => {
                c = P.bad;
                // the DarkOS items are apart: the rest of the repair was done
                let e = e.strip_prefix("DarkOS: ").map_or(e.clone(), |e| t.tx("O resto do reparo foi feito, mas os itens do DarkOS não voltaram: {e}", "The rest of the repair was done, but the DarkOS items did not come back: {e}").replace("{e}", e));
                why(t, &e)
            }
            Ok(Did::Changed(true)) => {
                c = P.warn;
                t.tx("Driver trocado. Ele passa a valer quando o PC reiniciar.", "Driver changed. It is used from the next restart on.").into()
            }
            Ok(Did::Changed(false)) => t.tx("Driver trocado.", "Driver changed.").into(),
            Ok(Did::TurnedOn) => t.tx("Dispositivo ligado.", "Device turned on.").into(),
            Ok(Did::Restarted) => t.tx("O dispositivo foi reiniciado.", "The device was restarted.").into(),
            Ok(Did::GoingBack(v)) => {
                c = P.warn;
                t.tx("A janela da NVIDIA para a versão {v} está aberta. Termine a instalação nela.", "NVIDIA's window for version {v} is open. Finish the installation there.").replace("{v}", v)
            }
            Ok(Did::UpdateFromZero) => t.tx("O Windows Update recomeçou do zero.", "Windows Update started afresh.").into(),
            Ok(Did::UpdateOffAgain) => t.tx("Os serviços voltaram a ficar desligados.", "The services are off again.").into(),
            Ok(Did::Exported(dir, bad)) => {
                folder = Some(dir.clone());
                if bad.is_empty() { t.tx("Cópia pronta.", "The copy is ready.").into() } else {
                    c = P.warn;
                    format!("{}\n{}", t.tx("Cópia pronta, menos estes:", "The copy is ready, without these:"), bad.join("\n"))
                }
            }
            Ok(Did::Forgotten) => t.tx("Pacote apagado.", "Package deleted.").into(),
            Ok(Did::CameraBack) => t.tx("O reparo foi desfeito.", "The repair was undone.").into(),
            Ok(Did::Camera(l)) if l.is_empty() => {
                c = P.warn;
                t.tx("O reparo terminou, mas nada do que está abaixo mudou.", "The repair finished, but nothing of what is below changed.").into()
            }
            Ok(Did::Camera(l)) => {
                format!("{}\n{}: {}", t.tx("Pronto. Reconecte a câmera se ela ainda não aparecer.", "Done. Reconnect the camera if it still does not show up."), t.tx("Resolvido", "Solved"), cam::names(t, l))
            }
            Ok(Did::Restored(l)) => {
                let n = |f: &dyn Fn(Status) -> bool| l.iter().filter(|e| f(e.result)).count();
                let (used, kept, bad) = (n(&|s| matches!(s, Status::Done | Status::Reboot)), n(&|s| s == Status::Kept), n(&|s| s == Status::Failed));
                c = if bad > 0 { P.warn } else { P.ok };
                let kept = if kept > 0 { t.tx("O Windows já usava um igual ou melhor em {n}.", "For {n}, Windows already used the same or a better one.").replace("{n}", &kept.to_string()) } else { String::new() };
                let bad: Vec<String> = l.iter().filter(|e| e.result == Status::Failed).map(|e| format!("{}: {}", e.device, why(t, &e.detail))).collect();
                [t.tx("{n} de volta no PC.", "{n} back on the PC.").replace("{n}", &drivers(t, used)), kept, bad.join("\n")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
            }
        };
        ui::notice(ui, c, &text);
        if let Some(dir) = folder && ui::act(ui, "FolderOpen", t.tx("Abrir a pasta", "Open the folder"), true).clicked() {
            dh_core::sys::open_path(&dir);
        }
        ui.add_space(8.0);
    }
}

impl dh_core::Page for Page {
    /// Puts Windows Update back after a DarkHub that closed halfway, also when this page is never opened; later looks once
    /// for something new.
    fn start(&mut self, ctx: &egui::Context) {
        let (seen, ctx) = (self.seen.clone(), ctx.clone());
        std::thread::spawn(move || {
            search::background(&seen);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        self.seen.badge(t)
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.away = true;
    }
    fn open_tab(&mut self, tab: &str) {
        if !self.installing {
            self.outcome = None; // the list, not how the last installation went
        }
        self.area = tab.strip_prefix("area:").and_then(|k| super::areas::KINDS.into_iter().find(|x| x.key() == k));
        self.tab = match tab {
            "updates" | "setup" => Tab::Updates,
            "backup" | "save" => Tab::Saved,
            "camera" => Tab::Camera,
            _ => Tab::Pc,
        };
        if tab == "setup" {
            self.setup = Some(Instant::now() + RETRY);
        }
        self.wish = ["install", "versions", "save"].contains(&tab).then(|| tab.into());
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        self.hear(&ctx);
        if !self.began {
            self.search(&ctx, false);
        }
        self.first_setup(&ctx, t);
        let (looking, busy) = (self.look.running(), self.busy());
        let mut todo = None;
        ui::page(ui, nav::name(t, "driver"), &self.status(t), |ui| {
            if looking {
                if ui::act(ui, "X", t.tx("Parar", "Stop"), true).clicked() {
                    self.stop();
                }
                ui::spinner(ui);
            } else if ui::again(ui, t, busy) && self.window.is_none() {
                todo = Some(Act::Look(false)); // F5 does not start it behind a window
                if self.tab == Tab::Camera {
                    self.camera.again(&ctx);
                }
            }
        });
        if self.s.reboot && !busy && self.setup.is_none() {
            ui::notice(ui, P.warn, t.tx("O Windows está esperando um reinício. Reinicie o PC antes de instalar outro driver.", "Windows is waiting for a restart. Restart the PC before installing another driver."));
            ui.add_space(8.0);
        }
        if self.setup.is_some() {
            let offline = !self.s.devices.is_empty() && matches!(self.s.wu, Some(search::Wu::Offline | search::Wu::Failed(_)));
            ui::notice(ui, P.corona, if offline || !looking { t.tx("Conecte este PC à internet pelo ícone de rede, perto do relógio. O DarkHub instala o driver da placa de vídeo sozinho assim que houver conexão.", "Connect this PC to the internet with the network icon, near the clock. DarkHub installs the graphics driver by itself as soon as there is a connection.") } else { t.tx("Procurando o driver da placa de vídeo e do que mais falta neste PC. A instalação começa sozinha.", "Looking for the driver of the graphics card and of what else is missing on this PC. The installation starts by itself.") });
            if offline && self.s.devices.iter().any(|d| d.needs() && super::areas::kind(d) == Some(Kind::Net)) {
                ui::help(ui, updates::by_phone(t));
            }
            if ui::act(ui, "X", t.tx("Prefiro escolher eu mesmo", "I would rather choose myself"), true).clicked() {
                self.setup = None;
            }
            ui.add_space(8.0);
        }
        let n = self.s.asks(&self.choices);
        let news = format!("{}{}", t.tx("Atualizações", "Updates"), if n > 0 { format!(" ({n})") } else { String::new() });
        let mut tab = self.tab;
        let parts = [(Tab::Pc, "Board", t.tx("Meu PC", "My PC")), (Tab::Updates, "DownloadCloud", news.as_str()), (Tab::Saved, "History", t.tx("Backup e histórico", "Backup and history")), (Tab::Camera, "Camera", t.tx("Câmera", "Camera"))];
        ui::side(ui, &mut tab, &parts, |ui, tab| {
            let a = match tab {
                Tab::Pc => self.pc(ui, cx),
                Tab::Updates => self.updates(ui, t),
                Tab::Saved => self.saved(ui, t),
                Tab::Camera => self.camera(ui, t),
            };
            todo = todo.take().or(a);
        });
        if tab != self.tab {
            (self.tab, self.area, self.device, self.said) = (tab, None, None, None);
        }
        self.wishes();
        if let Some(a) = self.windows(&ctx, t) {
            todo = Some(a);
        }
        if let Some(a) = todo {
            self.act(&ctx, a);
        }
    }
}

impl Page {
    /// Links from outside to a window that needs an answer first.
    fn wishes(&mut self) {
        let Some(w) = self.wish.as_deref() else { return };
        let card = self.s.card().cloned();
        self.window = match (w, card) {
            ("install", Some(d)) => match self.s.package(&d) {
                Some(p) => Some(Window::Install(vec![package_item(p, &self.s.devices)])),
                None if self.look.running() => return,
                None => None,
            },
            ("versions", Some(d)) => Some(Window::versions(d)),
            ("save", _) => match self.saved.window() {
                Some(w) => Some(w),
                None => return,
            },
            _ => return,
        };
        self.wish = None;
    }
}

#[cfg(test)]
mod tests;
