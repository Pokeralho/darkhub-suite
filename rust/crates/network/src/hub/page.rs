//! The screen of packages and extensions, and the questions that assistants and extensions put to the user.
use super::catalog::Download;
use super::frame::Frame;
use super::mcp::Mcp;
use super::model::{self, Problem};
use super::{Hub, Preview, Record, SHIPPED, ext, hardware, hub, preview, widgets};
use crate::sites::{Rest, shape, tool};
use crate::{Say, bits, lock, say};
use dh_core::i18n::{I18n, Lang};
use dh_core::nav::plain;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask, Job};
use dh_core::{Cx, settings, sys};
use eframe::egui::{self, Color32, Rect, RichText, Sense, TextEdit, Ui, pos2, vec2};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub(super) struct Live {
    pub(super) hub: Arc<Hub>,
    mcp: Arc<Mcp>,
}
pub(super) static LIVE: OnceLock<Live> = OnceLock::new();
static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Loads, answers assistants and watches the folders under development, with any page open.
fn begin(ctx: &egui::Context) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        ctx.on_begin_pass("darkhub-questions", Arc::new(|ui| questions(ui)));
        let c = ctx.clone();
        std::thread::spawn(move || {
            let h = hub().clone();
            let old = settings::electron_dir();
            let wait = h.import(&old);
            _ = h.ctx.set(c.clone());
            let mcp = Mcp::new(h.clone(), settings::data_dir().join("mcp.json"));
            hardware(); // asked for while drawing
            _ = LIVE.set(Live { hub: h.clone(), mcp });
            c.request_repaint();
            if !wait.is_empty() {
                let h = h.clone();
                std::thread::spawn(move || h.import_official(&old, wait));
            }
            h.dev_watch();
        });
    });
}
pub fn to_front() {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow};
    let h = HWND(WINDOW.load(Relaxed) as *mut _);
    if !h.is_invalid() {
        unsafe {
            _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
            _ = SetForegroundWindow(h);
        }
    }
}

/// The oldest question, over whatever page is open.
fn questions(ui: &mut Ui) {
    if WINDOW.load(Relaxed) == 0 && let Some(h) = crate::web::window() {
        WINDOW.store(h, Relaxed);
    }
    let Some(l) = LIVE.get() else { return };
    widgets::publish(&l.hub);
    let mut q = lock(&l.hub.asks);
    // whoever asked gave up waiting
    q.retain(|a| !a.over.load(Relaxed));
    let Some(a) = q.first() else { return };
    let t = I18n::new(crate::lang());
    let r = question(ui.ctx(), &t, a);
    if let Some(yes) = r {
        _ = q.remove(0).answer.send(yes);
    }
}
/// A question comes up over whatever the person is clicking, and another may be right behind it: the first moments do not
/// count as a yes.
const READ: f64 = 0.8;
fn question(ctx: &egui::Context, t: &I18n, a: &super::Ask) -> Option<bool> {
    let now = ctx.input(|i| i.time);
    let left = a.since.get().unwrap_or(now) + READ - now;
    a.since.set(Some(now + left - READ));
    if left > 0.0 {
        ctx.request_repaint_after(Duration::from_secs_f64(left));
    }
    let m = ui::modal(ctx, egui::Id::unique("hub-ask")).show(ctx, |ui| {
        ui.set_width(620.0);
        ui::section(ui, a.title.of(t));
        ui::help(ui, &format!("{} {}. {}", t.t("hub.mcp.asks"), a.who, t.tx("Nada muda se você recusar.", "Nothing changes if you decline.")));
        if let Some(p) = &a.preview {
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 230.0).clamp(200.0, 460.0)).show(ui, |ui| {
                preview::title(ui, t, &p.pkg, 46.0, &badges(t, p, None));
                about(ui, t, &p.pkg);
                preview::changes(ui, t, p);
            });
        }
        ui.add_space(8.0);
        // "no" is the easy one: what asks is a program
        ui.horizontal(|ui| (ui::button(ui, t.t("hub.mcp.deny"), true).clicked(), ui::button(ui, t.t("hub.mcp.allow"), left <= 0.0).clicked())).inner
    });
    // Esc or a click outside is a no, never a yes
    if m.inner.0 || m.should_close() { Some(false) } else { m.inner.1.then_some(true) }
}
fn badges(t: &I18n, p: &Preview, from: Option<&str>) -> Vec<(String, Color32)> {
    let (r, c) = preview::risk(t, p.risk);
    let mut all = vec![(r.to_string(), c), (from.unwrap_or(t.t("hub.tierLocal")).to_string(), P.muted)];
    if let Some(v) = &p.installed {
        all.push((format!("{} (v{v})", t.t("hub.isInstalled")), P.ok));
    }
    all
}
fn about(ui: &mut Ui, t: &I18n, pkg: &Value) {
    let d = model::text(&pkg["description"], t.lang);
    if !d.is_empty() {
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(d).color(P.soft)).wrap());
        ui.add_space(4.0);
    }
}

struct View {
    pkg: Value,
    got: Result<Preview, Vec<Problem>>,
    online: Option<Arc<Download>>,
}
enum Got {
    View(Box<Result<View, Say>>),
    Done(Result<Say, Say>),
    /// The catalogue is another one: its address, and whether it is trusted.
    Server(Result<(String, bool), Say>),
    Export(Result<Value, Say>),
    None,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Catalog,
    Installed,
    File,
    Ai,
}

/// What the server and the disk say, read on another thread.
#[derive(Default)]
struct Look {
    updates: Vec<(String, String)>,
    /// Address of the catalogue, and whether what it signs may count as official.
    server: (String, bool),
}
#[derive(Default)]
struct Ai {
    on: bool,
    url: String,
    token: String,
    error: Option<Say>,
    /// For Claude Desktop, ready to paste.
    desktop: String,
}
fn read_ai(m: &Mcp) -> Ai {
    let bridge = sys::bundled("electron/services/DarkHub.Mcp.exe");
    let desktop = serde_json::to_string_pretty(&json!({ "mcpServers": { "darkhub": { "command": bridge, "args": ["--config", m.file()] } } })).expect("plain data");
    let on = lock(&m.on).is_some();
    let error = lock(&m.error).clone();
    Ai { on, url: m.url(), token: m.token(), error, desktop }
}

/// Extension, "pages" or "widgets", and which one.
type Open = (String, &'static str, usize);

pub struct Page {
    tab: Tab,
    q: String,
    kind: String,
    sort: String,
    any_pc: bool,
    online: Option<Result<(Vec<Value>, u64), Say>>,
    search: Job<Result<Value, Say>>,
    more: bool,
    /// When what was typed goes to the online catalogue.
    due: Option<f64>,
    server: Option<String>,
    look: Job<Look>,
    known: Look,
    list: (u64, Vec<Record>),
    own: Vec<Value>,
    work: Job<Got>,
    /// The package being read, for the head of its page.
    opening: Option<Value>,
    view: Option<View>,
    msg: Option<Result<Say, Say>>,
    paste: Option<String>,
    /// Frames until the field has the keyboard: the click that opened it still belongs to the tile.
    focus: u8,
    export: Option<(String, String, Option<String>)>,
    file: Ask<PathBuf>,
    folder: Ask<PathBuf>,
    /// Where a package is saved; it goes with the question.
    save: Ask<(PathBuf, String)>,
    remove: Option<Record>,
    ai: Job<Ai>,
    mcp: Option<Ai>,
    token: bool,
    ask_token: bool,
    /// The browser of the extension that is open, or was until a moment ago.
    frame: Rest<Frame>,
    framed: Option<Open>,
    failed: Option<String>,
    said: bool,
    console: bool,
    open: Option<Open>,
    /// It came from the menu: there is no list to go back to.
    direct: bool,
    /// Asked for by `open_tab`, before the packages were read.
    want: Option<Want>,
}
impl Default for Page {
    fn default() -> Self {
        Self {
            tab: Tab::default(), q: String::new(), kind: String::new(), sort: String::new(), any_pc: false, online: None, search: Job::default(), more: false, due: None, server: None,
            look: Job::default(), known: Look::default(), list: (0, vec![]), own: vec![], work: Job::default(), opening: None, view: None, msg: None, paste: None, focus: 0, export: None,
            file: Ask::default(), folder: Ask::default(), save: Ask::default(), remove: None, ai: Job::default(), mcp: None, token: false, ask_token: false,
            frame: Rest::new(), framed: None, failed: None, said: false, console: false, open: None, direct: false, want: None,
        }
    }
}
enum Want {
    /// Menu id of the screen of an extension.
    Screen(String),
    /// The preview of a package of the catalogue.
    Preview(String),
}

impl Page {
    fn run(&mut self, ui: &Ui, f: impl FnOnce(&Arc<Hub>) -> Got + Send + 'static) {
        self.msg = None;
        self.work.start(ui.ctx(), move || LIVE.get().map_or(Got::None, |l| f(&l.hub)));
    }
    fn inspect(&mut self, ui: &Ui, pkg: Value, lang: Lang) {
        self.opening = Some(pkg.clone());
        self.run(ui, move |h| {
            let got = h.inspect(&pkg, false, lang);
            Got::View(Box::new(Ok(View { pkg, got, online: None })))
        });
    }
    /// `item`: what is already known of it.
    fn online_preview(&mut self, ui: &Ui, item: Value, lang: Lang) {
        let id = item["id"].as_str().unwrap_or_default().to_string();
        self.opening = Some(item);
        self.run(ui, move |h| Got::View(Box::new(h.download(&id, "latest").map_err(|e| Say::new(format!("Não foi possível abrir o pacote {id}. {}", e.pt), format!("Could not open the package {id}. {}", e.en))).map(|d| {
            let got = h.inspect(&d.pkg, d.official, lang);
            View { pkg: d.pkg.clone(), got, online: Some(Arc::new(d)) }
        }))));
    }
    /// A package somebody has: of any size, it is not read whole just to be refused.
    fn read(&mut self, ui: &Ui, f: PathBuf, lang: Lang) {
        self.run(ui, move |h| {
            let big = f.metadata().is_ok_and(|m| m.len() > 3 << 20);
            let s = if big { Err(say!("Pacote maior que 2 MB.", "Package larger than 2 MB.")) } else { std::fs::read_to_string(&f).map_err(Say::from) };
            Got::View(Box::new(s.and_then(|s| model::parse(&s)).map(|pkg| {
                let got = h.inspect(&pkg, false, lang);
                View { pkg, got, online: None }
            })))
        });
    }
    fn find(&mut self, ui: &Ui, more: bool) {
        let from = if more && let Some(Ok(o)) = &self.online { o.0.len() } else { 0 };
        (self.more, self.due) = (more, None);
        let (q, kind, sort) = (self.q.trim().to_string(), self.kind.clone(), self.sort.clone());
        self.search.start(ui.ctx(), move || match LIVE.get() {
            Some(l) => l.hub.search(&[("q", &q), ("type", &kind), ("sort", &sort), ("offset", &from.to_string()), ("limit", "30")]),
            None => Err(say!("DarkHub", "DarkHub")),
        });
    }
    fn answers(&mut self, ui: &Ui, l: &Live) {
        match self.work.poll() {
            Some(Ok(Got::View(v))) => {
                self.opening = None;
                match *v {
                    Ok(v) => self.view = Some(v),
                    Err(e) => self.msg = Some(Err(e)),
                }
            }
            Some(Ok(Got::Done(r))) => {
                // the preview shows how everything is now
                if let Some((pkg, online)) = self.view.as_ref().map(|v| (v.pkg.clone(), v.online.clone())) {
                    let lang = crate::lang();
                    self.run(ui, move |h| {
                        let got = h.inspect(&pkg, online.as_ref().is_some_and(|d| d.official), lang);
                        Got::View(Box::new(Ok(View { pkg, got, online })))
                    });
                }
                self.msg = Some(r);
            }
            Some(Ok(Got::Server(r))) => self.msg = Some(r.map(|s| {
                // the field follows what is known again, and the updates are asked of the new one
                (self.known.server, self.server, self.online, self.list.0) = (s, None, None, 0);
                say!("Servidor trocado.", "Server changed.")
            })),
            Some(Ok(Got::Export(r))) => match r {
                Ok(p) => {
                    if let Some(e) = &mut self.export {
                        e.2 = serde_json::to_string_pretty(&p).ok();
                    }
                }
                Err(e) => self.msg = Some(Err(e)),
            },
            Some(Err(())) => {
                self.opening = None;
                self.msg = Some(Err(say!("A operação parou no meio. Confira a aba Instalados.", "The operation stopped halfway. Check the Installed tab.")));
            }
            _ => {}
        }
        if let Some(r) = self.search.poll() {
            let r = r.unwrap_or_else(|()| Err(say!("A busca parou.", "The search stopped.")));
            match r {
                // the next part did not come: what is already there stays
                Err(e) if self.more && matches!(self.online, Some(Ok(_))) => self.msg = Some(Err(e)),
                r => {
                    let old = if self.more { self.online.take().and_then(Result::ok).map(|o| o.0).unwrap_or_default() } else { vec![] };
                    self.online = Some(r.map(|v| (old.into_iter().chain(v["items"].as_array().cloned().unwrap_or_default()).collect(), v["total"].as_u64().unwrap_or(0))));
                }
            }
        }
        if let Some(Ok(u)) = self.look.poll() {
            self.known = u;
        }
        if let Some(Ok(a)) = self.ai.poll() {
            self.mcp = Some(a);
        }
        // a file chosen during an installation waits for it: another job would lose its answer
        if !self.work.running()
            && let Some((f, s)) = self.save.poll()
        {
            self.run(ui, move |_| Got::Done(dh_core::settings::write_atomic(&f, s.as_bytes()).map(|()| say!("Salvo em {}", "Saved to {}", f.display())).map_err(Say::from)));
        }
        if !self.work.running()
            && let Some(f) = self.file.poll()
        {
            self.read(ui, f, crate::lang());
        }
        if !self.work.running()
            && let Some(f) = self.folder.poll()
        {
            let f = f.display().to_string();
            self.run(ui, move |h| Got::Done(h.dev_load(&f, true).map(|_| say!("Extensão carregada. Ela recarrega sozinha quando um arquivo muda.", "Extension loaded. It reloads by itself when a file changes."))));
        }
        let n = l.hub.change.load(Relaxed) + 1;
        if self.list.0 != n {
            let what = |l: &[Record]| l.iter().map(|r| [r.pkg["id"].to_string(), r.pkg["version"].to_string()]).collect::<Vec<_>>();
            let was = (self.list.0 > 0).then(|| what(&self.list.1));
            self.list = (n, l.hub.list());
            // an installation writes the list at every step: the server is asked only when a package came or went
            if was != Some(what(&self.list.1)) {
                let h = l.hub.clone();
                self.look.start(ui.ctx(), move || {
                    let s = h.server();
                    Look { server: (s.url.clone(), s.trusted()), updates: h.updates().unwrap_or_default() } // offline: no updates to show
                });
            }
            // an extension changed or went away while its browser was there
            if let Some(o) = &self.framed {
                let r = self.list.1.iter().find(|r| r.pkg["id"] == o.0.as_str());
                if r.is_none_or(|r| self.frame.it.borrow().as_ref().is_some_and(|f| r.pkg != f.pkg)) {
                    if r.is_none() && self.open.as_ref() == Some(o) {
                        self.open = None;
                    }
                    self.close_frame();
                }
            }
        }
    }
    fn close_frame(&mut self) {
        (self.framed, self.failed, self.said) = (None, None, false);
        let old = self.frame.it.borrow_mut().take();
        drop(old);
    }
    /// Off the screen, and gone after a while.
    fn rest(&mut self) {
        self.said = false;
        if let Some(f) = &mut *self.frame.it.borrow_mut() {
            f.web.hide();
        }
        self.frame.leave(|_| true);
    }
    fn open_ext(&mut self, o: Open, direct: bool) {
        if self.framed.as_ref() != Some(&o) {
            self.close_frame();
        }
        self.frame.come();
        (self.open, self.direct, self.failed, self.msg) = (Some(o), direct, None, None);
    }

    /// The page of one package. It is read before it is there, so the head comes first.
    fn package(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.work.running();
        let mut back = ui::small(ui, (ui::icon_image("ArrowLeft", 14.0, P.soft), t.tx("Voltar", "Back"))).clicked() || self.remove.is_none() && ui::back_keys(ui);
        back &= !busy || self.view.is_none();
        ui.add_space(4.0);
        bits::said(ui, t, &mut self.msg);
        let pkg = self.view.as_ref().map(|v| &v.pkg).or(self.opening.as_ref()).cloned().unwrap_or_default();
        let from = self.view.as_ref().and_then(|v| v.online.as_ref()).map(|d| t.t(match d.source["tier"].as_str() {
            Some("official") => "hub.tier.official",
            Some("verified") => "hub.tier.verified",
            _ => "hub.tier.community",
        })).or(self.own.contains(&pkg).then(|| t.tx("vem com o DarkHub", "comes with DarkHub")));
        let is_ext = pkg["type"] == "extension";
        let (mut install, mut update, mut save, mut remove, mut run) = (false, false, false, false, false);
        let got = self.view.as_ref().and_then(|v| v.got.as_ref().ok());
        ui::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.set_min_height(66.0);
                ui::at_right(ui, |ui| {
                    if let (Some(v), Some(p)) = (&self.view, got) {
                        bits::dots(ui, t.tx("Mais", "More"), |ui| {
                            save |= bits::item(ui, "Save", t.t("hub.saveFile"));
                            if let Some(hub) = v.online.as_ref().and_then(|d| d.source["hub"].as_str())
                                && bits::item(ui, "ExternalLink", t.t("hub.onSite"))
                            {
                                sys::open_url(&format!("{hub}/p/{}", p.pkg["id"].as_str().unwrap_or_default()));
                            }
                        });
                        if let Some(old) = &p.installed {
                            let new = p.pkg["version"].as_str().unwrap_or_default();
                            let newer = v.online.is_some() && model::order(new, old).is_gt();
                            if newer {
                                update = ui::go(ui, "Download", &format!("{} v{new}", t.t("hub.update")), !busy && p.applicable).clicked();
                            } else if is_ext {
                                run = ui::go(ui, "AppWindow", t.tx("Abrir", "Open"), !busy).clicked();
                            }
                            remove = ui::act(ui, if is_ext { "Trash2" } else { "Undo2" }, if is_ext { t.tx("Remover", "Remove") } else { t.t("hub.uninstall") }, !busy).clicked();
                        } else {
                            install = ui::go(ui, "Download", t.t("hub.install"), !busy && p.applicable).clicked();
                        }
                    }
                    if busy && self.view.is_some() {
                        ui::spinner(ui);
                    }
                });
                ui.vertical(|ui| {
                    let b = got.map(|p| badges(t, p, from)).unwrap_or_default();
                    preview::title(ui, t, &pkg, 56.0, &b);
                });
            });
            about(ui, t, &pkg);
        });
        ui.add_space(4.0);
        match self.view.as_ref().map(|v| &v.got) {
            Some(Ok(p)) => {
                if let Some(r) = self.list.1.iter().find(|r| r.pkg["id"] == p.pkg["id"]) {
                    trouble(ui, t, r);
                }
                preview::changes(ui, t, p);
                ui.add_space(4.0);
                let promise = |ui: &mut Ui, icon: &'static str, s: &str| ui.horizontal(|ui| {
                    ui::icon(ui, icon, 15.0, P.muted);
                    ui::help(ui, s);
                });
                if !is_ext {
                    promise(ui, "Undo2", t.t("hub.safety"));
                }
                if self.view.as_ref().is_some_and(|v| v.online.is_some()) {
                    promise(ui, "Fingerprint", t.t("hub.signed"));
                }
            }
            Some(Err(e)) => preview::refused(ui, t, e),
            None => {
                ui.horizontal(|ui| (ui::spinner(ui), ui.label(RichText::new(t.t("hub.reading")).color(P.muted))));
                for _ in 0..4 {
                    ui::skeleton(ui, vec2(ui.available_width(), 46.0));
                }
            }
        }
        if save {
            self.keep(ui, &pkg);
        }
        if remove {
            self.remove = self.list.1.iter().find(|r| r.pkg["id"] == pkg["id"]).cloned();
        }
        if run {
            self.open_ext((pkg["id"].as_str().unwrap_or_default().into(), first(&pkg), 0), false);
        }
        let online = self.view.as_ref().and_then(|v| v.online.clone());
        if update && let Some(d) = online.clone() {
            // what the user has just seen, not whatever is newest by now
            self.run(ui, move |h| Got::Done(h.update_online(&d, "DarkHub")));
        }
        if install {
            self.run(ui, move |h| Got::Done(match online {
                Some(d) => h.install_online(&d),
                None => h.install(&pkg, false, Value::Null, false),
            }));
        }
        if back {
            (self.view, self.opening, self.msg) = (None, None, None);
            if busy {
                self.work = Job::default(); // only reading: nobody waits for it now
            }
        }
    }
    fn keep(&mut self, ui: &Ui, pkg: &Value) {
        let name = format!("{}.darkhub.json", pkg["id"].as_str().unwrap_or("preset"));
        let text = serde_json::to_string_pretty(pkg).expect("plain data") + "\n";
        self.save.open(ui.ctx(), move |d| Some((d.set_file_name(name).add_filter("DarkHub", &["json"]).save_file()?, text)));
    }

    fn catalog(&mut self, ui: &mut Ui, t: &I18n) {
        if self.online.is_none() && !self.search.running() {
            self.find(ui, false);
        }
        this_pc(ui, t);
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            let was = self.kind.clone();
            for (k, name) in [("", t.t("hub.allTypes")), ("preset", "Presets"), ("module", t.tx("Módulos", "Modules")), ("extension", t.tx("Extensões", "Extensions"))] {
                if ui::pick(ui, self.kind == k, name).clicked() {
                    self.kind = k.into();
                }
            }
            let mut again = was != self.kind;
            if matches!(self.online, Some(Ok(_))) {
                ui.add_space(8.0);
                let all = [("", "hub.sort.popular"), ("trending", "hub.sort.trending"), ("top", "hub.sort.top"), ("new", "hub.sort.new")];
                let was = self.sort.clone();
                let now = all.iter().find(|a| a.0 == self.sort).map_or("", |a| a.1);
                let r = ui::combo("hub-sort").selected_text(t.t(now)).show_ui(ui, |ui| all.iter().for_each(|a| _ = ui::choice(ui, &mut self.sort, a.0.into(), t.t(a.1))));
                crate::named(&r.response, t.tx("Ordem", "Order"));
                again |= was != self.sort;
            }
            // also while the first answer is on its way: it would come for everything
            if again && !matches!(self.online, Some(Err(_))) {
                self.find(ui, false);
            }
            if self.search.running() {
                ui::spinner(ui);
            }
        });
        ui.add_space(4.0);
        // what is typed goes to the server when the person stops
        if let Some(d) = self.due {
            let left = d - ui.input(|i| i.time);
            if left <= 0.0 && !self.search.running() { self.find(ui, false) } else { ui.ctx().request_repaint_after(Duration::from_secs_f64(left.max(0.05))) }
        }

        let q = plain(self.q.trim());
        let own: Vec<(&Value, bool)> = self.own.iter().filter(|p| {
            let hay = plain(&format!("{} {} {} {}", p["id"], model::text(&p["name"], t.lang), model::text(&p["description"], t.lang), p["tags"]));
            hay.contains(&q) && (self.kind.is_empty() || p["type"] == self.kind.as_str())
        }).map(|p| (p, model::mismatch(&p["when"], hardware()).is_none())).collect();
        let items: &[Value] = if let Some(Ok(o)) = &self.online { &o.0 } else { &[] };
        // the same package twice in one page would be a puzzle
        let own: Vec<_> = own.into_iter().filter(|(p, _)| !items.iter().any(|i| i["id"] == p["id"])).collect();
        let hidden = items.iter().filter(|i| i["fits"] == false).count() + own.iter().filter(|o| !o.1).count();
        let shown: Vec<&Value> = items.iter().filter(|i| self.any_pc || i["fits"] != false).collect();
        let own: Vec<_> = own.into_iter().filter(|o| self.any_pc || o.1).collect();
        let not_here = || (t.t("hub.notFor").to_string(), P.warn);
        let mut wish = None;
        if !shown.is_empty() {
            ui::grid(ui, 300.0, shown.len(), |ui, n| {
                let i = shown[n];
                let mut notes = vec![];
                if let Some(k @ ("official" | "verified")) = i["tier"].as_str() {
                    notes.push((t.t(&format!("hub.tier.{k}")).to_string(), P.corona));
                }
                if let Some(k @ ("medium" | "high")) = i["risk"].as_str() {
                    notes.push((t.t(&format!("hub.risk.{k}")).to_string(), if k == "high" { P.bad } else { P.warn }));
                }
                if i["fits"] == false {
                    notes.push(not_here());
                }
                let rate = &i["rating"];
                if rate["count"].as_u64().unwrap_or(0) > 0 {
                    notes.push((format!("{} / 5 ({})", t.num(rate["avg"].as_f64().unwrap_or(0.0), 1), rate["count"]), P.muted));
                }
                if let Some(n) = i["installs"].as_u64().filter(|n| *n > 0) {
                    notes.push((format!("{n} {}", t.t("hub.installs")), P.muted));
                }
                if preview::tile(ui, t, i, &notes, self.list.1.iter().any(|r| r.pkg["id"] == i["id"]), i["fits"] != false) {
                    wish = Some((i.clone(), true));
                }
            });
            if let Some(Ok((all, total))) = &self.online && (all.len() as u64) < *total {
                let mut more = false;
                ui::middle(ui, |ui| more = ui::button(ui, t.t("hub.more"), !self.search.running()).clicked());
                if more {
                    wish = Some((Value::Null, true));
                }
            }
        }
        if !own.is_empty() {
            if !shown.is_empty() {
                ui.add_space(6.0);
                ui::section(ui, t.tx("Vêm com o DarkHub", "Come with DarkHub"));
            }
            ui::grid(ui, 300.0, own.len(), |ui, n| {
                let (p, fits) = own[n];
                let mut notes = vec![];
                match model::check(p, false) {
                    Ok(r) if r > model::Risk::Low => notes.push((preview::risk(t, r).0.to_string(), preview::risk(t, r).1)),
                    _ => {}
                }
                if !fits {
                    notes.push(not_here());
                }
                notes.push(match p["type"].as_str() {
                    Some("extension") => (t.tx("abre no DarkHub", "opens in DarkHub").into(), P.muted),
                    _ => (format!("{} {}", p["items"].as_array().map_or(0, Vec::len), t.t("hub.items")), P.muted),
                });
                if preview::tile(ui, t, p, &notes, self.list.1.iter().any(|r| r.pkg["id"] == p["id"]), fits) {
                    wish = Some((p.clone(), false));
                }
            });
        }
        if shown.is_empty() && own.is_empty() && !self.search.running() {
            ui::empty(ui, "Search", t.t("hub.empty"), t.tx("Tente outra palavra ou outro tipo.", "Try another word or another type."), |_| {});
        }
        ui.add_space(4.0);
        if hidden > 0 {
            let words = match (self.any_pc, hidden) {
                (true, _) => t.t("hub.onlyFits").to_string(),
                (_, 1) => t.tx("Mostrar também 1 que não serve neste PC", "Also show 1 that does not fit this PC").into(),
                (_, n) => t.tx("Mostrar também {} que não servem neste PC", "Also show {} that do not fit this PC").replace("{}", &n.to_string()),
            };
            if ui::more(ui, &words).clicked() {
                self.any_pc = !self.any_pc;
            }
        }
        let mut retry = false;
        if let Some(Err(e)) = &self.online {
            ui.horizontal(|ui| {
                ui::icon(ui, "Cloud", 14.0, P.faint);
                ui::help(ui, t.tx("O catálogo online não respondeu. Estes vêm com o DarkHub e funcionam sem ele.", "The online catalogue did not answer. These come with DarkHub and work without it.")).on_hover_text(e.of(t));
                retry = !self.search.running() && ui::small(ui, t.tx("Tentar de novo", "Try again")).clicked();
            });
        }
        if retry {
            self.find(ui, false);
        }
        match wish {
            Some((Value::Null, _)) => self.find(ui, true),
            Some((i, true)) => self.online_preview(ui, i, t.lang),
            Some((p, false)) => self.inspect(ui, p, t.lang),
            None => {}
        }
    }

    fn installed(&mut self, ui: &mut Ui, t: &I18n, l: &Live) {
        if l.hub.unread {
            ui::notice(ui, P.bad, t.tx("A lista de pacotes não pôde ser lida: outro programa está usando o arquivo. Ela não foi apagada. Até o DarkHub ser aberto de novo, nada é instalado nem removido.", "The package list could not be read: another program is using the file. It was not deleted. Until DarkHub is opened again, nothing is installed or removed."));
        } else if l.hub.broken {
            ui::notice(ui, P.bad, t.tx("Uma parte da lista de pacotes não pôde ser lida e foi guardada numa cópia ao lado dela. O que esses pacotes mudaram continua mudado.", "A part of the package list could not be read and was kept in a copy beside it. What those packages changed is still changed."));
        }
        let wait = lock(&l.hub.waiting).join(", ");
        if !wait.is_empty() {
            ui::notice(ui, P.warn, &format!("{} {wait}", t.tx("Pacotes oficiais da edição Electron que ainda não vieram, porque a assinatura não pôde ser conferida no Hub. O DarkHub tenta de novo quando abrir com internet:", "Official packages of the Electron edition that have not come yet, because the signature could not be checked at the Hub. DarkHub tries again when it opens with internet:")));
        }
        if self.list.1.is_empty() {
            let mut go = false;
            ui::empty(ui, "Package", t.tx("Nada instalado ainda", "Nothing installed yet"), t.tx("O que você instalar aparece aqui, com um botão que devolve tudo ao que era.", "What you install shows up here, with a button that puts everything back."), |ui| go = ui::go(ui, "LayoutGrid", t.tx("Ver o catálogo", "See the catalogue"), true).clicked());
            if go {
                self.tab = Tab::Catalog;
            }
            return;
        }
        let busy = self.work.running();
        let all = std::mem::take(&mut self.list.1); // back below: a copy of every package in every frame is a lot
        for r in &all {
            let id = r.pkg["id"].as_str().unwrap_or_default().to_string();
            let new = self.known.updates.iter().find(|u| u.0 == id).map(|u| u.1.clone());
            let mut open = None;
            let (mut see, mut update, mut remove) = (false, false, false);
            ui::card(ui, |ui| ui.push_id(&id, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.set_min_height(46.0);
                    ui::at_right(ui, |ui| {
                        bits::dots(ui, t.tx("Mais", "More"), |ui| {
                            see |= bits::item(ui, "Eye", if r.is_ext() { t.tx("O que ela pode fazer", "What it can do") } else { t.tx("O que ele mudou", "What it changed") });
                            if r.is_ext() {
                                for (kind, icon) in [("pages", "AppWindow"), ("widgets", "LayoutGrid")] {
                                    for (n, c) in r.pkg["contributes"][kind].as_array().into_iter().flatten().enumerate() {
                                        let name = model::text(&c["title"], t.lang);
                                        let label = if kind == "pages" { format!("{} {name}", t.tx("Abrir", "Open")) } else { format!("{} {name}", t.tx("Abrir o cartão", "Open the card")) };
                                        if bits::item(ui, icon, &label) {
                                            open = Some((id.clone(), if kind == "pages" { "pages" } else { "widgets" }, n));
                                        }
                                    }
                                }
                                remove |= !busy && bits::item(ui, "Trash2", t.tx("Remover a extensão", "Remove the extension"));
                            }
                        });
                        if r.is_ext() {
                            if ui::act(ui, "AppWindow", t.tx("Abrir", "Open"), true).clicked() {
                                open = Some((id.clone(), first(&r.pkg), 0));
                            }
                        } else {
                            remove |= ui::act(ui, "Undo2", t.t("hub.uninstall"), !busy).clicked();
                        }
                        if let Some(v) = &new {
                            update = ui::act(ui, "Download", &format!("{} v{v}", t.t("hub.update")), !busy).clicked();
                        }
                    });
                    ui::glyph(ui, preview::icon(&r.pkg), ui::here(ui.ctx()).tint, 46.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add(egui::Label::new(RichText::new(model::text(&r.pkg["name"], t.lang)).font(theme::semibold(14.5)).color(P.strong)).truncate());
                            if r.source["dev"].is_string() {
                                ui::badge(ui, t.t("ext.devBadge"), P.warn);
                            }
                            if r.risk > model::Risk::Low {
                                let (s, c) = preview::risk(t, r.risk);
                                ui::badge(ui, s, c);
                            }
                        });
                        ui.add(egui::Label::new(RichText::new(format!("{} · v{} · {}", preview::kind(t, &r.pkg), r.pkg["version"].as_str().unwrap_or_default(), bits::moment(&r.at))).size(12.0).color(P.muted)).truncate()).on_hover_text(&id);
                    });
                });
                trouble(ui, t, r);
            }));
            if see {
                self.inspect(ui, r.pkg.clone(), t.lang);
            }
            if update {
                // its page shows what the new version changes, with the button that updates
                self.online_preview(ui, r.pkg.clone(), t.lang);
            }
            if remove {
                self.remove = Some(r.clone());
            }
            if let Some(o) = open {
                self.open_ext(o, false);
            }
        }
        self.list.1 = all;
    }

    fn create(&mut self, ui: &mut Ui, t: &I18n, l: &Live) {
        let lang = t.lang;
        // a form takes the place of the drop area, so that both fit in a small window
        let form = self.paste.is_some() || self.export.is_some();
        if !form && ui::drop_zone(ui, "FileCode", t.t("hub.open"), t.tx("Solte um arquivo .darkhub.json aqui ou clique para escolher", "Drop a .darkhub.json file here or click to choose")).clicked() {
            self.file.open(ui.ctx(), |d| d.add_filter("DarkHub", &["json"]).pick_file());
        }
        ui.add_space(4.0);
        ui::grid(ui, 300.0, 2, |ui, n| {
            let tint = ui::here(ui.ctx()).tint;
            if n == 0 {
                if ui::tile(ui, "Sliders", tint, t.t("hub.exportMine"), t.tx("Os ajustes que estão ligados neste PC, num arquivo para guardar ou compartilhar", "The tweaks that are on in this PC, in a file to keep or to share"), None).clicked() {
                    (self.export, self.paste) = (Some((t.t("hub.myPc").into(), String::new(), None)), None);
                }
            } else if ui::tile(ui, "Clipboard", tint, t.t("hub.paste"), t.tx("O texto de um pacote, como o que o Claude escreve", "The text of a package, such as what Claude writes"), None).clicked() {
                (self.paste, self.export) = (Some(String::new()), None);
                self.focus = 2;
            }
        });
        if let Some(p) = &mut self.paste {
            let (mut go, mut no) = (false, false);
            ui::card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui::section(ui, t.t("hub.paste"));
                ui::help(ui, t.t("hub.pasteHint"));
                let r = egui::ScrollArea::vertical().id_salt("hub-paste").max_height(220.0).show(ui, |ui| ui.add(TextEdit::multiline(p).code_editor().desired_rows(8).desired_width(f32::INFINITY))).inner;
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, t.t("hub.paste")));
                if self.focus > 0 {
                    self.focus -= 1;
                    if self.focus == 0 { r.request_focus() } else { ui.ctx().request_repaint() }
                }
                ui.horizontal(|ui| {
                    go = ui::go(ui, "Check", t.t("hub.check"), !p.trim().is_empty() && !self.work.running()).clicked();
                    no = ui::button(ui, t.t("hub.cancel"), true).clicked();
                });
            });
            if go {
                match model::parse(p) {
                    Ok(p) => {
                        self.paste = None;
                        self.inspect(ui, p, lang);
                    }
                    Err(e) => self.msg = Some(Err(e)), // what was pasted stays, to be corrected
                }
            } else if no {
                self.paste = None;
            }
        }
        if let Some(mut e) = self.export.take() {
            let (name, github, text) = &mut e;
            let (mut go, mut close, mut open, mut save) = (false, false, false, false);
            let busy = self.work.running();
            ui::card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui::at_right(ui, |ui| close = ui::icon_button(ui, "X", t.t("hub.close")).clicked());
                    ui::section(ui, t.t("hub.exportTitle"));
                });
                ui::help(ui, t.t("hub.exportHint"));
                ui::grid(ui, 240.0, 2, |ui, n| {
                    let (label, v, max) = if n == 0 { (t.t("hub.exportName"), &mut *name, 60) } else { (t.t("hub.exportGithub"), &mut *github, 39) };
                    let a = ui.label(RichText::new(label).size(12.5).color(P.soft));
                    ui.add(TextEdit::singleline(v).char_limit(max).desired_width(f32::INFINITY)).labelled_by(a.id);
                    if n == 1 {
                        ui::help(ui, t.tx("Opcional. Só é preciso para publicar no Hub.", "Optional. Only needed to publish on the Hub."));
                    }
                });
                if let Some(s) = text {
                    let r = egui::ScrollArea::vertical().id_salt("hub-export").max_height(220.0).show(ui, |ui| ui.add(TextEdit::multiline(&mut s.as_str()).code_editor().desired_width(f32::INFINITY))).inner;
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, t.t("hub.exportTitle")));
                }
                ui.horizontal_wrapped(|ui| {
                    if let Some(s) = text {
                        save = ui::go(ui, "Save", t.t("hub.saveFile"), true).clicked();
                        if ui::act(ui, "Copy", t.t("hub.copy"), true).clicked() {
                            ui.ctx().copy_text(s.clone());
                        }
                        open = ui::button(ui, t.t("hub.openAsPackage"), true).clicked();
                        if matches!(self.online, Some(Ok(_))) && !github.trim().is_empty() && ui::button(ui, t.t("hub.publish"), true).clicked() {
                            sys::open_url(&format!("{}/publish", self.known.server.0));
                        }
                        go = ui::act(ui, "RefreshCw", t.t("hub.generate"), !busy).clicked();
                    } else {
                        go = ui::go(ui, "Sliders", t.t("hub.generate"), !busy).clicked();
                    }
                    if busy {
                        ui::spinner(ui);
                    }
                });
            });
            let pkg = text.as_ref().and_then(|s| model::parse(s).ok());
            let (n, g) = (name.clone(), github.clone());
            if go {
                // the id of a package always has an author: "local" for one that is not published
                let g = if g.trim().is_empty() { "local".into() } else { g };
                self.run(ui, move |h| Got::Export(h.export(&n, &g)));
            }
            if let Some(p) = pkg {
                if save {
                    self.keep(ui, &p);
                } else if open {
                    self.inspect(ui, p, lang);
                }
            }
            if !close {
                self.export = Some(e);
            }
        }
        ui.add_space(4.0);
        ui::fold(t.tx("Para quem desenvolve", "For developers")).show(ui, |ui| self.develop(ui, t, l));
    }

    fn develop(&mut self, ui: &mut Ui, t: &I18n, l: &Live) {
        let busy = self.work.running() || self.folder.running();
        let pick = ui::setting(ui, "Puzzle", t.t("ext.devLoad"), t.t("ext.devHint"), |ui| ui::act(ui, "FolderOpen", t.tx("Escolher pasta", "Choose a folder"), !busy).clicked());
        if pick {
            self.folder.open(ui.ctx(), |d| d.pick_folder());
        }
        let mut stop = None;
        for (f, e) in lock(&l.hub.dev).iter() {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| {
                    if ui::small(ui, t.t("ext.devStop")).clicked() {
                        stop = Some(f.clone());
                    }
                });
                ui.add_space(40.0);
                ui::icon(ui, "FolderOpen", 14.0, P.muted);
                ui.add(egui::Label::new(RichText::new(f).font(theme::mono(12.0)).color(P.soft)).truncate());
            });
            if let Some(e) = e {
                ui.label(RichText::new(e.of(t)).color(P.warn));
            }
        }
        if let Some(f) = stop {
            self.run(ui, move |h| h.dev_drop(&f).map_or_else(|e| Got::Done(Err(e)), |()| Got::None));
        }
        ui.add_space(8.0);
        let mut now = self.server.clone().unwrap_or_else(|| if self.known.server.0 == super::catalog::OFFICIAL { String::new() } else { self.known.server.0.clone() });
        let other = !self.known.server.0.is_empty() && self.known.server.0 != super::catalog::OFFICIAL;
        let help = if other { t.t(if self.known.server.1 { "hub.customTrusted" } else { "hub.customServer" }) } else { t.t("hub.serverHint") };
        let save = ui::setting(ui, "Server", t.tx("Servidor do catálogo", "Catalogue server"), help, |ui| {
            let go = ui::button(ui, t.t("hub.save"), !busy).clicked();
            let r = ui.add(TextEdit::singleline(&mut now).hint_text("https://").desired_width(220.0));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t.t("hub.serverUrl")));
            if r.changed() {
                self.server = Some(now.clone()); // what was typed stays when the change does not work
            }
            go
        });
        if save {
            self.run(ui, move |h| Got::Server(h.set_server(&now).map(|()| {
                let s = h.server();
                (s.url.clone(), s.trusted())
            })));
        }
    }

    fn assistants(&mut self, ui: &mut Ui, t: &I18n, l: &Live) {
        let busy = self.ai.running();
        if self.mcp.is_none() && !busy {
            let m = l.mcp.clone();
            self.ai.start(ui.ctx(), move || read_ai(&m));
        }
        let Some(a) = &self.mcp else {
            ui::skeleton(ui, vec2(ui.available_width(), 74.0));
            return;
        };
        let mut on = a.on;
        ui::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui::setting(ui, "Bot", t.t("hub.mcp.enable"), t.t("hub.mcp.hint"), |ui| {
                ui.add_enabled_ui(!busy, |ui| ui::switch(ui, &mut on, t.t("hub.mcp.enable")));
            });
            ui.horizontal(|ui| {
                ui.add_space(40.0);
                if a.on {
                    ui::badge(ui, t.t("hub.mcp.running"), P.ok);
                    ui.label(RichText::new(&a.url).font(theme::mono(12.0)).color(P.soft));
                } else {
                    ui::badge(ui, t.t("hub.mcp.stopped"), P.muted);
                }
                ui::tip(ui, t.t("hub.mcp.tools"));
            });
            if let Some(e) = &a.error {
                ui::notice(ui, P.bad, e.of(t));
            }
        });
        if on != a.on {
            let m = l.mcp.clone();
            self.ai.start(ui.ctx(), move || {
                m.set(on);
                read_ai(&m)
            });
        }
        let line = |token: &str| format!("claude mcp add --transport http darkhub {} --header \"Authorization: Bearer {token}\"", a.url);
        let beside = ui.available_width() >= 850.0;
        ui::grid(ui, 420.0, 2, |ui, n| ui::card(ui, |ui| {
            ui.set_width(ui.available_width());
            if beside {
                ui.set_min_height(186.0);
            }
            let code = |ui: &mut Ui, s: &str| egui::Frame::new().fill(P.bg).corner_radius(9).inner_margin(10).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(s).font(theme::mono(11.5)).color(P.soft)).wrap());
            });
            if n == 0 {
                ui::section(ui, "Claude Code");
                ui::help(ui, t.tx("Cole este comando no terminal, uma vez.", "Paste this command in the terminal, once."));
                code(ui, &line(if self.token { &a.token } else { "<token>" }));
                ui.horizontal_wrapped(|ui| {
                    if ui::act(ui, "Copy", t.tx("Copiar com o token", "Copy with the token"), true).clicked() {
                        ui.ctx().copy_text(line(&a.token));
                    }
                    let name = t.t(if self.token { "hub.mcp.hideToken" } else { "hub.mcp.showToken" });
                    if ui::icon_button(ui, if self.token { "EyeOff" } else { "Eye" }, name).clicked() {
                        self.token = !self.token;
                    }
                    if ui::icon_button(ui, "RefreshCw", t.t("hub.mcp.regen")).clicked() {
                        self.ask_token = true;
                    }
                });
            } else {
                ui::section(ui, "Claude Desktop");
                ui::help(ui, t.tx("Vai no arquivo de configuração dele, em Desenvolvedor.", "It goes in its configuration file, under Developer."));
                code(ui, &a.desktop);
                if ui::act(ui, "Copy", t.tx("Copiar configuração", "Copy configuration"), true).clicked() {
                    ui.ctx().copy_text(a.desktop.clone());
                }
            }
        }));
        // before the old token stops working
        if self.ask_token && let Some(yes) = ui::confirm(ui.ctx(), t, "hub-token", &format!("{}?", t.t("hub.mcp.regen")), t.tx("Os assistentes já conectados param de funcionar até receberem o token novo.", "Assistants that are already connected stop working until they get the new token."), t.t("hub.mcp.regen")) {
            self.ask_token = false;
            if yes {
                let m = l.mcp.clone();
                self.ai.start(ui.ctx(), move || {
                    m.renew();
                    read_ai(&m)
                });
            }
        }
    }

    /// An open extension takes the whole page: one line, and the rest is hers.
    fn extension(&mut self, ui: &mut Ui, cx: &mut Cx, l: &Live) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        let Some((id, kind, n)) = self.open.clone() else { return };
        let Some(r) = self.list.1.iter().find(|r| r.pkg["id"] == id.as_str()) else {
            self.open = None;
            return;
        };
        let slot = self.frame.it.clone();
        let mut slot = slot.borrow_mut();
        let failed = self.failed.clone().or(slot.as_ref().and_then(|f| f.web.failed()));
        let waits = failed.is_none() && slot.as_ref().is_none_or(|f| f.web.loading());
        let (mut back, mut reload, mut say) = (false, false, None);
        ui.add_space(-12.0);
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            if !self.direct {
                back = tool(ui, "ArrowLeft", t.tx("Voltar", "Back"), true, &mut say);
            }
            ui::icon(ui, preview::icon(&r.pkg), 20.0, ui::here(&ctx).tint);
            ui.add_space(4.0);
            ui.label(RichText::new(model::text(&r.pkg["name"], t.lang)).font(theme::semibold(16.0)).color(P.strong));
            ui.add_space(10.0);
            reload = tool(ui, "RefreshCw", t.t("ext.reload"), true, &mut say);
            if tool(ui, "Terminal", t.t("ext.console"), true, &mut say) {
                self.console = !self.console;
            }
            ui.add_space(8.0);
            if waits {
                ui::spinner(ui);
            }
            let title = model::text(&r.pkg["contributes"][kind][n]["title"], t.lang);
            let title = if title == model::text(&r.pkg["name"], t.lang) { String::new() } else { title };
            ui.label(RichText::new(say.map_or(title, String::from)).size(12.5).color(P.muted));
            if r.source["dev"].is_string() {
                ui::badge(ui, t.t("ext.devBadge"), P.warn);
            }
        });
        if self.console {
            ui::card(ui, |ui| {
                ui.set_width(ui.available_width());
                let logs = lock(&l.hub.logs);
                let all = logs.get(&id).map_or(&[][..], |l| &l[..]);
                if all.is_empty() {
                    ui::help(ui, t.t("ext.consoleEmpty"));
                }
                egui::ScrollArea::vertical().max_height(140.0).stick_to_bottom(true).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (level, s) in all {
                        ui.label(RichText::new(s).font(theme::mono(12.0)).color(match *level {
                            "error" => P.bad,
                            "warn" => P.warn,
                            _ => P.soft,
                        }));
                    }
                });
            });
        }
        let area = {
            let (c, top) = (ui.clip_rect(), ui.cursor().top());
            let full = Rect::from_min_max(pos2(ui.max_rect().left() - 14.0, top), pos2(ui.max_rect().right() + 14.0, (c.bottom() - 12.0).max(top + 300.0)));
            ui.allocate_exact_size(vec2(ui.available_width(), (full.height() - 34.0).max(0.0)), Sense::hover());
            full.intersect(Rect::from_min_max(pos2(c.left() + 8.0, top), pos2(c.right() - 8.0, f32::INFINITY)))
        };
        if let Some(e) = &failed {
            let mut u = ui.new_child(egui::UiBuilder::new().id_salt("failed").max_rect(area).layout(egui::Layout::top_down(egui::Align::Center)));
            u.add_space((area.height() * 0.5 - 130.0).max(0.0));
            ui::empty(&mut u, "Puzzle", t.t("ext.loadError"), e, |ui| reload |= ui::go(ui, "RefreshCw", t.t("common.retry"), true).clicked());
        }
        if back || reload {
            drop(slot);
            if back {
                self.open = None;
                self.rest();
            } else {
                self.close_frame();
            }
            ctx.request_repaint();
            return;
        }
        if slot.is_none() && failed.is_none() {
            shape(ui, area);
            if crate::web::window().is_none() {
                ctx.request_repaint_after(Duration::from_millis(200)); // the window is not on screen yet
            } else if !std::mem::replace(&mut self.said, true) {
                ctx.request_repaint();
            } else {
                self.framed = self.open.clone();
                match Frame::open(&ctx, &l.hub, &id, kind, n, t.lang) {
                    Ok(f) => *slot = Some(f),
                    Err(e) => self.failed = Some(e),
                }
                ctx.request_repaint();
            }
            return;
        }
        let Some(f) = &mut *slot else { return };
        if f.sensors() {
            *lock(&l.hub.sensors) = ext::readings(&cx.sensors.snapshot());
        }
        f.deliver();
        if failed.is_none() {
            f.web.place(&ctx, area);
        }
        f.wishes(cx);
    }
}

/// What is wrong with something installed, and what removing it would leave.
fn trouble(ui: &mut Ui, t: &I18n, r: &Record) {
    if let Some(p) = &r.problem {
        ui::notice(ui, P.warn, &format!("{} {p}", t.tx("Incompleto; remova para voltar ao que era:", "Incomplete; remove it to go back:")));
    }
    if let Some(l) = super::import::lost_note(&r.lost) {
        ui::help(ui, l.of(t));
    }
}
/// What an extension opens with: its screen, or its card when it only has that.
fn first(pkg: &Value) -> &'static str {
    if pkg["contributes"]["pages"][0].is_object() { "pages" } else { "widgets" }
}
/// What the conditions of the packages are compared with.
fn this_pc(ui: &mut Ui, t: &I18n) {
    let hw = hardware();
    let laptop = hw.chassis == "laptop";
    let mut all = vec![t.t(if laptop { "hub.hw.laptop" } else { "hub.hw.desktop" }).to_string(), format!("Windows {}", hw.os_build)];
    if hw.darkos {
        all[1] = format!("DarkOS ({})", all[1]);
    }
    all.extend(hw.cpu_vendor.map(|v| if v == "intel" { "Intel".to_string() } else { "AMD".into() }));
    all.extend(hw.gpu_names.first().cloned());
    all.push(format!("{} GB", hw.ram_gb));
    if hw.net_wired {
        all.push(t.tx("internet por cabo", "wired connection").into());
    }
    ui.horizontal(|ui| {
        ui::icon(ui, if laptop { "Laptop" } else { "Monitor" }, 15.0, P.muted);
        ui.add(egui::Label::new(RichText::new(format!("{} {}", t.tx("Este PC:", "This PC:"), all.join(" · "))).size(12.5).color(P.muted)).truncate()).on_hover_text(t.t("hub.thisPc"));
    });
}

/// The form every package id has; anything else in a link is ignored.
fn package_id(s: &str) -> bool {
    let part = |p: &str, max: usize| (2..=max).contains(&p.len()) && !p.starts_with('-') && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    s.split_once('.').is_some_and(|(a, b)| part(a, 39) && part(b, 63))
}

/// The app is closing: the browsers of the home page go before their window.
impl Drop for Page {
    fn drop(&mut self) {
        widgets::end();
    }
}
impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        begin(ctx);
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.rest();
        if self.direct {
            self.open = None;
        }
    }
    /// Also the menu id of the screen of an extension, and `install:<package>`, which only shows the preview.
    fn open_tab(&mut self, tab: &str) {
        if tab.starts_with("ext__") {
            self.want = Some(Want::Screen(tab.into()));
            return;
        }
        if let Some(id) = tab.strip_prefix("install:") {
            if package_id(id) {
                self.want = Some(Want::Preview(id.into()));
            }
            return;
        }
        self.tab = match tab {
            "installed" => Tab::Installed,
            "file" => Tab::File,
            "ai" => Tab::Ai,
            _ => Tab::Catalog,
        };
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        begin(ui.ctx());
        let Some(l) = LIVE.get() else {
            ui::head(ui, t, |_| {});
            ui::grid(ui, 300.0, 6, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 142.0)));
            return;
        };
        if self.own.is_empty() {
            self.own = SHIPPED.iter().map(|s| model::parse(s.1).unwrap_or_default()).chain(ext::shipped()).collect();
        }
        self.answers(ui, l);
        match self.want.take() {
            Some(Want::Screen(s)) => {
                let o = widgets::screens(&self.list.1).find(|x| x.0 == s).map(|x| (x.1.to_string(), "pages", x.2));
                match o {
                    Some(o) => self.open_ext(o, true),
                    None => (self.open, self.msg) = (None, Some(Err(t.t("ext.notInstalled").to_string().into()))),
                }
            }
            // one thing at a time: an installation in progress ends first
            Some(w @ Want::Preview(_)) if self.work.running() => self.want = Some(w),
            Some(Want::Preview(id)) => {
                if self.open.take().is_some() {
                    self.rest();
                }
                (self.view, self.tab) = (None, Tab::Catalog);
                // one that comes with DarkHub needs no internet
                match self.own.iter().find(|p| p["id"] == id.as_str()).cloned() {
                    Some(p) => self.inspect(ui, p, t.lang),
                    None => self.online_preview(ui, json!({ "id": id, "name": id }), t.lang),
                }
            }
            None => {}
        }
        if self.open.is_some() {
            return self.extension(ui, cx, l);
        }
        if self.view.is_some() || self.opening.is_some() {
            self.package(ui, t);
        } else {
            ui::head(ui, t, |ui| {
                if self.tab == Tab::Catalog {
                    let r = ui::search(ui, &mut self.q, t.t("hub.searchLabel"), 220.0);
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.due = Some(0.0);
                    } else if r.changed() && !matches!(self.online, Some(Err(_))) {
                        self.due = Some(ui.input(|i| i.time) + 0.5);
                    }
                }
            });
            bits::said(ui, t, &mut self.msg);
            let have = match self.list.1.len() {
                0 => t.t("hub.tab.installed").to_string(),
                n => format!("{} ({n})", t.t("hub.tab.installed")),
            };
            let was = self.tab;
            let mut tab = was;
            ui::side(ui, &mut tab, &[(Tab::Catalog, "LayoutGrid", t.t("hub.tab.catalog")), (Tab::Installed, "Package", &have), (Tab::File, "Upload", t.tx("Criar e importar", "Create and import")), (Tab::Ai, "Bot", t.t("hub.tab.ai"))], |ui, tab| match tab {
                Tab::Catalog => self.catalog(ui, t),
                Tab::Installed => self.installed(ui, t, l),
                Tab::File => self.create(ui, t, l),
                Tab::Ai => self.assistants(ui, t, l),
            });
            // a button inside may have changed it too
            if tab != was {
                self.tab = tab;
            }
            if let Some(f) = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))) && !self.work.running() {
                self.read(ui, f, t.lang);
            }
        }
        if let Some(r) = &self.remove {
            let name = model::text(&r.pkg["name"], t.lang);
            let text = if r.is_ext() { t.tx("A extensão e os dados que ela guardou são apagados. Isso não tem volta.", "The extension and the data it kept are deleted. There is no way back.").to_string() } else {
                match r.undo.len() {
                    0 if !r.lost.is_empty() => t.tx("O pacote sai da lista, sem mudar nada no Windows.", "The package leaves the list, and nothing changes in Windows.").into(),
                    0 => t.tx("Nada precisa voltar: o pacote só sai da lista.", "Nothing has to go back: the package only leaves the list.").into(),
                    1 => t.tx("1 mudança volta ao valor de antes do pacote.", "1 change goes back to the value before the package.").into(),
                    n => format!("{n} {}", t.tx("mudanças voltam ao valor de antes do pacote.", "changes go back to the value before the package.")),
                }
            };
            let text = super::import::lost_note(&r.lost).map_or(text.clone(), |l| format!("{text}\n{}", l.of(t)));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "hub-remove", &format!("{} {name}?", t.tx("Remover", "Remove")), &text, if r.is_ext() { t.tx("Remover", "Remove") } else { t.t("hub.uninstall") }) {
                let id = r.pkg["id"].as_str().unwrap_or_default().to_string();
                self.remove = None;
                if yes {
                    self.run(ui, move |h| Got::Done(h.uninstall(&id)));
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn links_only_open_previews() {
        let mut p = Page::default();
        for bad in ["install:", "install:x", "install:Eu.Teste", "install:eu.te/../x", "install:eu.a b", "install:-eu.teste", "install:eu.teste.x"] {
            dh_core::Page::open_tab(&mut p, bad);
            assert!(p.want.is_none(), "{bad}");
        }
        dh_core::Page::open_tab(&mut p, "install:pokeralho.gaming-essentials");
        assert!(matches!(&p.want, Some(Want::Preview(i)) if i == "pokeralho.gaming-essentials"));
    }

    /// Another catalogue: what was typed stays until the change ends, and then the field and the links are those of the new one.
    #[test]
    fn the_field_follows_the_server_that_was_chosen() {
        let (h, _) = super::super::test_hub("server");
        std::fs::create_dir_all(&h.dir).unwrap();
        std::fs::write(h.dir.join("server.json"), r#"{"url":"http://127.0.0.1:9","key":"x"}"#).unwrap();
        let l = Live { mcp: Mcp::new(h.clone(), h.dir.join("mcp.json")), hub: h };
        let mut p = Page::default();
        (p.known.server, p.server) = (("http://127.0.0.1:9".into(), false), Some(String::new()));
        let ctx = egui::Context::default();
        let turn = |p: &mut Page| for _ in 0..20 {
            ctx.run_ui(Default::default(), |ui| p.answers(ui, &l)).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        turn(&mut p);
        assert_eq!((p.known.server.0.as_str(), p.server.as_deref()), ("http://127.0.0.1:9", Some("")));
        l.hub.set_server("").unwrap();
        let s = l.hub.server();
        p.work.start(&egui::Context::default(), move || Got::Server(Ok((s.url.clone(), s.trusted()))));
        turn(&mut p);
        assert_eq!((p.known.server.clone(), p.server.clone()), ((super::super::catalog::OFFICIAL.to_string(), true), None));
        assert!(matches!(&p.msg, Some(Ok(_))));
    }

    /// A question shows what would change, and only the button says yes.
    #[test]
    fn questions_need_a_click() {
        let (h, _) = super::super::test_hub("ask");
        let p = h.inspect(&super::super::model::test_pkg(json!([{ "registry": { "path": r"HKCU\Software\DarkHubNativeTestX", "name": "abc", "type": "dword", "value": 5 } }])), false, Lang::En).unwrap_or_else(|e| panic!("{}", model::all(&e).en));
        for (click, soon, want) in [(Some("hub.mcp.allow"), false, Some(true)), (Some("hub.mcp.allow"), true, None), (Some("hub.mcp.deny"), true, Some(false)), (None, true, Some(false))] {
            let a = super::super::Ask { who: "Claude".into(), title: "Install Teste".to_string().into(), preview: Some(p.clone()), answer: std::sync::mpsc::channel().0, since: Default::default(), over: Default::default() };
            let mut s = Harness::builder().with_size([800.0, 600.0]).with_step_dt(0.05).build_ui_state(move |ui, (got, ready): &mut (Option<bool>, bool)| {
                if !std::mem::replace(ready, true) {
                    egui_extras::install_image_loaders(ui.ctx());
                    dh_core::theme::install(ui.ctx()); // counts from the next frame
                } else if got.is_none() {
                    *got = question(ui.ctx(), &I18n::new(Lang::En), &a);
                }
            }, (None, false));
            s.run_steps(3);
            assert!(s.state().0.is_none());
            s.get_by_label_contains("DarkHubNativeTestX\\abc");
            if !soon {
                s.run_steps(20); // a person who reads it
            }
            match click {
                Some(k) => s.get_by_label(I18n::new(Lang::En).t(k)).click(),
                None => s.key_press(egui::Key::Escape),
            }
            s.run_steps(3);
            assert_eq!(s.state().0, want, "{click:?} {soon}");
        }
    }
}
