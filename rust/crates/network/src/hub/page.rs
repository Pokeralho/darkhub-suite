//! The screen of packages and extensions, and the questions that assistants and extensions put to the user.
use super::catalog::Download;
use super::frame::Frame;
use super::mcp::Mcp;
use super::model::{self, Problem, Risk};
use super::{Hub, Preview, Record, SHIPPED, ext, hub};
use crate::{Say, lock, say};
use dh_core::i18n::{I18n, Lang};
use dh_core::nav::plain;
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use dh_core::{Cx, settings, sys};
use eframe::egui::{self, RichText, TextEdit, Ui, vec2};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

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
    super::widgets::publish(&l.hub);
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
fn question(ctx: &egui::Context, t: &I18n, a: &super::Ask) -> Option<bool> {
    let m = ui::modal(ctx, egui::Id::unique("hub-ask")).show(ctx, |ui| {
        ui.set_width(620.0);
        ui::section(ui, a.title.of(t));
        ui::help(ui, &format!("{} {}. {}", t.t("hub.mcp.asks"), a.who, t.tx("Nada muda se você recusar.", "Nothing changes if you decline.")));
        if let Some(p) = &a.preview {
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| preview(ui, t, p, None));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| (ui::button(ui, t.t("hub.mcp.deny"), true).clicked(), ui::button(ui, t.t("hub.mcp.allow"), true).clicked())).inner
    });
    // Esc or a click outside is a no, never a yes
    if m.inner.0 || m.should_close() { Some(false) } else { m.inner.1.then_some(true) }
}

fn risk(ui: &mut Ui, t: &I18n, r: Risk) {
    let (k, c) = [("low", P.ok), ("medium", P.warn), ("high", P.bad)][r as usize];
    ui.label(RichText::new(t.t(&format!("hub.risk.{k}"))).color(c));
}
fn preview(ui: &mut Ui, t: &I18n, p: &Preview, tier: Option<&str>) {
    let s = |k: &str| p.pkg[k].as_str().unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui::section(ui, &model::text(&p.pkg["name"], t.lang));
        risk(ui, t, p.risk);
        ui.label(RichText::new(tier.unwrap_or(t.t("hub.tierLocal"))).color(P.muted));
    });
    ui::help(ui, &format!("{}  v{}  {} @{}", s("id"), s("version"), t.t("hub.by"), p.pkg["author"]["github"].as_str().unwrap_or_default()));
    let d = model::text(&p.pkg["description"], t.lang);
    if !d.is_empty() {
        ui.label(d);
    }
    if let Some(why) = &p.not_for {
        ui::notice(ui, P.warn, &format!("{}: {why}", t.t("hub.notFor")));
    }
    if let Some(v) = &p.installed {
        ui.label(RichText::new(format!("{} (v{v})", t.t("hub.isInstalled"))).color(P.ok));
    }
    let is_ext = p.pkg["type"] == "extension";
    if is_ext {
        ui::help(ui, t.t("ext.previewHint"));
    }
    ui.add_space(4.0);
    for r in &p.rows {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&r.group).color(P.muted).size(12.5));
            ui.label(RichText::new(&r.title).color(P.strong));
            if is_ext {
                ui.label(RichText::new(&r.target).color(P.muted));
                return;
            }
            let (word, c) = if r.missing { ("hub.missing", P.muted) } else if r.done { ("hub.already", P.ok) } else { ("hub.willChange", P.corona) };
            ui.label(RichText::new(t.t(word)).color(c).size(12.5));
        });
        if !is_ext {
            let now = r.current.as_deref().unwrap_or(if r.missing { "--" } else { t.t("hub.absent") });
            ui.label(RichText::new(if r.done || r.missing { now.to_string() } else { format!("{now}  ->  {}", r.target) }).font(dh_core::theme::mono(12.0)).color(P.soft));
        }
        if !r.note.is_empty() {
            ui::help(ui, &r.note);
        }
    }
    if !p.skipped.is_empty() {
        ui.collapsing(format!("{} ({})", t.t("hub.skipped"), p.skipped.len()), |ui| {
            for r in &p.skipped {
                ui.label(format!("{}: {} ({})", r.group, r.title, r.target));
            }
        });
    }
    if !p.findings.is_empty() {
        ui.collapsing(format!("{} ({})", t.t("ext.findings"), p.findings.len()), |ui| {
            for f in p.findings.iter().take(20) {
                ui.label(RichText::new(format!("{}:{}  {}", f.file, f.line, t.tx(f.pt, f.en))).color(if f.high { P.warn } else { P.soft }));
            }
        });
    }
    for u in p.pkg["evidence"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if ui.link(u).clicked() {
            sys::open_url(u);
        }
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

#[derive(Default)]
pub struct Page {
    tab: Tab,
    q: String,
    kind: String,
    sort: String,
    any_pc: bool,
    online: Option<Result<(Vec<Value>, u64), Say>>,
    search: Job<Result<Value, Say>>,
    more: bool,
    server: Option<String>,
    updates: Vec<(String, String)>,
    look: Job<Vec<(String, String)>>,
    list: (u64, Vec<Record>),
    own: Vec<Value>,
    work: Job<Got>,
    view: Option<View>,
    /// Bring the package that was just opened into sight.
    reveal: bool,
    msg: Option<Result<Say, Say>>,
    paste: Option<String>,
    export: Option<(String, String, Option<String>)>,
    remove: Option<Record>,
    token: bool,
    ask_token: bool,
    frame: Option<Result<Frame, String>>,
    /// Extension, "pages" or "widgets", and which one.
    open: Option<(String, &'static str, usize)>,
    /// It came from the menu: there is no list to go back to.
    direct: bool,
    /// Asked for by `open_tab`, before the packages were read.
    want: Option<Want>,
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
        self.run(ui, move |h| {
            let got = h.inspect(&pkg, false, lang);
            Got::View(Box::new(Ok(View { pkg, got, online: None })))
        });
    }
    fn online_preview(&mut self, ui: &Ui, id: String, lang: Lang) {
        self.run(ui, move |h| Got::View(Box::new(h.download(&id, "latest").map(|d| {
            let got = h.inspect(&d.pkg, d.official, lang);
            View { pkg: d.pkg.clone(), got, online: Some(Arc::new(d)) }
        }))));
    }
    fn find(&mut self, ui: &Ui, more: bool) {
        let from = if more && let Some(Ok(o)) = &self.online { o.0.len() } else { 0 };
        self.more = more;
        let (q, kind, sort) = (self.q.trim().to_string(), self.kind.clone(), self.sort.clone());
        self.search.start(ui.ctx(), move || match LIVE.get() {
            Some(l) => l.hub.search(&[("q", &q), ("type", &kind), ("sort", &sort), ("offset", &from.to_string()), ("limit", "30")]),
            None => Err(say!("DarkHub", "DarkHub")),
        });
    }
    fn answers(&mut self, ui: &Ui, l: &Live) {
        match self.work.poll() {
            Some(Ok(Got::View(v))) => match *v {
                Ok(v) => (self.view, self.reveal) = (Some(v), true),
                Err(e) => self.msg = Some(Err(e)),
            },
            Some(Ok(Got::Done(r))) => {
                self.msg = Some(r);
                // the preview shows how everything is now
                if let Some(v) = self.view.take() {
                    let msg = self.msg.take();
                    let official = v.online.as_ref().is_some_and(|d| d.official);
                    let lang = crate::lang();
                    self.run(ui, move |h| {
                        let got = h.inspect(&v.pkg, official, lang);
                        Got::View(Box::new(Ok(View { got, ..v })))
                    });
                    self.msg = msg;
                }
            }
            Some(Ok(Got::Export(r))) => match r {
                Ok(p) => {
                    if let Some(e) = &mut self.export {
                        e.2 = serde_json::to_string_pretty(&p).ok();
                    }
                }
                Err(e) => self.msg = Some(Err(e)),
            },
            Some(Err(())) => self.msg = Some(Err(say!("A operação parou no meio. Confira a aba Instalados.", "The operation stopped halfway. Check the Installed tab."))),
            _ => {}
        }
        if let Some(r) = self.search.poll() {
            let r = r.unwrap_or_else(|()| Err(say!("A busca parou.", "The search stopped.")));
            let old = if self.more { self.online.take().and_then(Result::ok).map(|o| o.0).unwrap_or_default() } else { vec![] };
            self.online = Some(r.map(|v| (old.into_iter().chain(v["items"].as_array().cloned().unwrap_or_default()).collect(), v["total"].as_u64().unwrap_or(0))));
        }
        if let Some(Ok(u)) = self.look.poll() {
            self.updates = u;
        }
        let n = l.hub.change.load(Relaxed) + 1;
        if self.list.0 != n {
            self.list = (n, l.hub.list());
            let h = l.hub.clone();
            self.look.start(ui.ctx(), move || h.updates().unwrap_or_default()); // offline: no updates to show
            // an extension changed or went away while it was open
            if let (Some(o), Some(Ok(f))) = (&self.open, &self.frame) && let r = self.list.1.iter().find(|r| r.pkg["id"] == o.0.as_str()) && r.is_none_or(|r| r.pkg != f.pkg) {
                self.frame = None;
                if r.is_none() {
                    self.open = None;
                }
            }
        }
    }

    fn package(&mut self, ui: &mut Ui, t: &I18n, l: &Live) {
        let Some(v) = &self.view else { return };
        let busy = self.work.running();
        let (mut install, mut update, mut close, mut save, mut remove) = (false, false, false, false, false);
        let top = ui.cursor().min;
        ui::card(ui, |ui| {
            match &v.got {
                Err(e) => {
                    ui::section(ui, t.t("hub.invalid"));
                    for p in e {
                        ui.horizontal_wrapped(|ui| (ui.label(RichText::new(&p.path).font(dh_core::theme::mono(12.0)).color(P.muted)), ui.label(p.say.of(t))));
                    }
                }
                Ok(p) => {
                    let tier = v.online.as_ref().map(|d| t.t(match d.source["tier"].as_str() {
                        Some("official") => "hub.tier.official",
                        Some("verified") => "hub.tier.verified",
                        _ => "hub.tier.community",
                    }));
                    let own = self.own.iter().any(|o| *o == v.pkg).then(|| t.tx("vem com o DarkHub", "comes with DarkHub"));
                    preview(ui, t, p, tier.or(own));
                    ui.add_space(6.0);
                    ui::help(ui, t.t("hub.safety"));
                    if v.online.is_some() {
                        ui::help(ui, t.t("hub.signed"));
                    }
                }
            }
            ui.horizontal_wrapped(|ui| {
                if let Ok(p) = &v.got {
                    if let Some(old) = &p.installed {
                        let new = p.pkg["version"].as_str().unwrap_or_default();
                        if v.online.is_some() && model::order(new, old).is_gt() && (!p.admin || sys::elevated()) {
                            update = ui::primary(ui, &format!("{} v{new}", t.t("hub.update")), !busy && p.applicable).clicked();
                        }
                        remove = ui::button(ui, t.t("hub.uninstall"), !busy).clicked();
                    } else if !p.admin || sys::elevated() {
                        let n = p.rows.iter().filter(|r| !r.done && !r.missing).count();
                        let label = if p.pkg["type"] == "extension" { t.t("hub.install").to_string() } else { format!("{} ({n} {})", t.t("hub.install"), t.t("hub.changes")) };
                        install = ui::primary(ui, &label, !busy && p.applicable).clicked();
                    }
                    save = ui::button(ui, t.t("hub.saveFile"), true).clicked();
                    if v.online.is_some() && ui::button(ui, t.t("hub.onSite"), true).clicked() {
                        sys::open_url(&format!("{}/p/{}", l.hub.server().url, p.pkg["id"].as_str().unwrap_or_default()));
                    }
                }
                close = ui::button(ui, t.t("hub.close"), true).clicked();
                if busy {
                    dh_core::ui::spinner(ui);
                }
            });
            if v.got.as_ref().is_ok_and(|p| p.admin) {
                ui::admin_gate(ui, t, "presets");
            }
        });
        if std::mem::take(&mut self.reveal) {
            ui.scroll_to_rect(egui::Rect::from_min_max(top, ui.min_rect().max), Some(egui::Align::TOP));
        }
        ui.add_space(8.0);
        let (pkg, online) = (v.pkg.clone(), v.online.clone());
        if save {
            self.save(&pkg);
        }
        if remove {
            self.remove = l.hub.record(pkg["id"].as_str().unwrap_or_default());
        }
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
        if close {
            self.view = None;
        }
    }
    fn save(&mut self, pkg: &Value) {
        let name = format!("{}.darkhub.json", pkg["id"].as_str().unwrap_or("preset"));
        if let Some(f) = rfd::FileDialog::new().set_file_name(name).add_filter("DarkHub", &["json"]).save_file() {
            let r = std::fs::write(&f, serde_json::to_string_pretty(pkg).expect("plain data") + "\n");
            self.msg = Some(r.map(|()| say!("Salvo em {}", "Saved to {}", f.display())).map_err(Say::from));
        }
    }

    fn catalog(&mut self, ui: &mut Ui, t: &I18n, l: &Live) {
        if self.online.is_none() && !self.search.running() {
            self.find(ui, false);
        }
        ui.horizontal_wrapped(|ui| {
            let r = ui.add(TextEdit::singleline(&mut self.q).hint_text(t.t("hub.searchPh")).char_limit(100).desired_width(320.0));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t.t("hub.searchLabel")));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let pick = |ui: &mut Ui, id: &str, name: &str, v: &mut String, all: &[(&str, &str)]| {
                let was = v.clone();
                let now = all.iter().find(|a| a.0 == *v).map_or("", |a| a.1);
                let r = dh_core::ui::combo(id).selected_text(t.t(now)).show_ui(ui, |ui| all.iter().for_each(|a| _ = dh_core::ui::choice(ui, v, a.0.into(), t.t(a.1))));
                crate::named(&r.response, name);
                *v != was
            };
            let a = pick(ui, "hub-type", t.tx("Tipo", "Type"), &mut self.kind, &[("", "hub.allTypes"), ("preset", "hub.type.preset"), ("module", "hub.type.module"), ("extension", "hub.type.extension")]);
            let offline = matches!(self.online, Some(Err(_)));
            let b = !offline && pick(ui, "hub-sort", t.tx("Ordem", "Order"), &mut self.sort, &[("", "hub.sort.popular"), ("trending", "hub.sort.trending"), ("top", "hub.sort.top"), ("new", "hub.sort.new")]);
            if ui::button(ui, if offline { t.tx("Tentar o catálogo online", "Try the online catalogue") } else { t.t("hub.searchBtn") }, !self.search.running()).clicked() || !offline && (enter || a || b) {
                self.find(ui, false);
            }
            if self.search.running() {
                dh_core::ui::spinner(ui);
            }
        });
        let mut wish = None;
        match &self.online {
            Some(Err(e)) => { ui::help(ui, t.tx("O catálogo online não está disponível agora. A lista abaixo vem com o DarkHub e funciona sem ele.", "The online catalogue is not available now. The list below comes with DarkHub and works without it.")).on_hover_text(e.of(t)); }
            Some(Ok((items, total))) => {
                let mut fits = !self.any_pc;
                if dh_core::ui::check(ui, &mut fits, t.t("hub.onlyFits")).changed() {
                    self.any_pc = !fits;
                }
                let shown: Vec<&Value> = items.iter().filter(|i| self.any_pc || i["fits"] != false).collect();
                if shown.is_empty() {
                    ui::help(ui, t.t("hub.empty"));
                }
                for i in shown {
                    let tier = t.t(&format!("hub.tier.{}", i["tier"].as_str().unwrap_or("community"))).to_string();
                    let rate = &i["rating"];
                    let note = if rate["count"].as_u64().unwrap_or(0) > 0 { format!("{} ({})", t.num(rate["avg"].as_f64().unwrap_or(0.0), 1), rate["count"]) } else { t.t("hub.noRatings").into() };
                    if item(ui, t, i, &format!("{tier}  {note}  {} {}", i["installs"].as_u64().unwrap_or(0), t.t("hub.installs")), i["installedVersion"].is_string()) {
                        wish = Some(Err(i["id"].as_str().unwrap_or_default().to_string()));
                    }
                }
                if (items.len() as u64) < *total && ui::button(ui, t.t("hub.more"), !self.search.running()).clicked() {
                    wish = Some(Err(String::new()));
                }
            }
            None => {}
        }
        ui.add_space(8.0);
        ui::section(ui, t.tx("Vêm com o DarkHub", "Come with DarkHub"));
        let q = plain(self.q.trim());
        for p in &self.own {
            let hay = plain(&format!("{} {} {} {}", p["id"], model::text(&p["name"], t.lang), model::text(&p["description"], t.lang), p["tags"]));
            let kind = p["type"].as_str().unwrap_or_default();
            if !hay.contains(&q) || !self.kind.is_empty() && self.kind != kind {
                continue;
            }
            if item(ui, t, p, t.t(&format!("hub.type.{kind}")), self.list.1.iter().any(|r| r.pkg["id"] == p["id"])) {
                wish = Some(Ok(p.clone()));
            }
        }
        let lang = t.lang;
        match wish {
            Some(Ok(p)) => self.inspect(ui, p, lang),
            Some(Err(id)) if id.is_empty() => self.find(ui, true),
            Some(Err(id)) => self.online_preview(ui, id, lang),
            None => {}
        }
        ui.collapsing(t.tx("Servidor do catálogo (desenvolvimento)", "Catalogue server (development)"), |ui| {
            let mut now = self.server.take().unwrap_or_else(|| {
                let s = l.hub.server();
                if s.url == super::catalog::OFFICIAL { String::new() } else { s.url }
            });
            ui.horizontal(|ui| {
                let label = ui.label(t.t("hub.serverUrl"));
                ui.add(TextEdit::singleline(&mut now).hint_text(t.t("hub.serverHint")).desired_width(280.0)).labelled_by(label.id);
                if ui::button(ui, t.t("hub.save"), !self.work.running()).clicked() {
                    let url = now.clone();
                    self.online = None;
                    self.run(ui, move |h| Got::Done(h.set_server(&url).map(|()| say!("Servidor trocado.", "Server changed."))));
                }
            });
            self.server = Some(now);
            let s = l.hub.server();
            if s.url != super::catalog::OFFICIAL {
                ui::help(ui, t.t(if s.trusted() { "hub.customTrusted" } else { "hub.customServer" }));
            }
        });
    }

    fn installed(&mut self, ui: &mut Ui, t: &I18n, l: &Live) {
        if l.hub.broken {
            ui::notice(ui, P.bad, t.tx("A lista de pacotes não pôde ser lida e foi guardada como installed.broken.json. O que os pacotes mudaram continua mudado.", "The package list could not be read and was kept as installed.broken.json. What the packages changed is still changed."));
        }
        let wait = lock(&l.hub.waiting).join(", ");
        if !wait.is_empty() {
            ui::notice(ui, P.warn, &format!("{} {wait}", t.tx("Pacotes oficiais da edição Electron que ainda não vieram, porque a assinatura não pôde ser conferida no Hub. O DarkHub tenta de novo quando abrir com internet:", "Official packages of the Electron edition that have not come yet, because the signature could not be checked at the Hub. DarkHub tries again when it opens with internet:")));
        }
        if self.list.1.is_empty() {
            ui::help(ui, t.t("hub.none"));
        }
        let busy = self.work.running();
        for r in self.list.1.clone() {
            let id = r.pkg["id"].as_str().unwrap_or_default().to_string();
            ui::card(ui, |ui| ui.push_id(&id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(model::text(&r.pkg["name"], t.lang)).color(P.strong));
                    risk(ui, t, r.risk);
                    if r.source["dev"].is_string() {
                        ui.label(RichText::new(t.t("ext.devBadge")).color(P.warn));
                    }
                });
                let when = chrono::DateTime::parse_from_rfc3339(&r.at).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format("%d/%m/%Y %H:%M").to_string());
                ui::help(ui, &format!("{id}  v{}  {when}", r.pkg["version"].as_str().unwrap_or_default()));
                if let Some(p) = &r.problem {
                    ui::notice(ui, P.warn, &format!("{} {p}", t.tx("Incompleto; remova para voltar ao que era:", "Incomplete; remove it to go back:")));
                }
                if let Some(l) = super::import::lost_note(&r.lost) {
                    ui::help(ui, l.of(t));
                }
                ui.horizontal_wrapped(|ui| {
                    if r.is_ext() {
                        for kind in ["pages", "widgets"] {
                            for (n, c) in r.pkg["contributes"][kind].as_array().into_iter().flatten().enumerate() {
                                let name = model::text(&c["title"], t.lang);
                                let label = if kind == "pages" { format!("{} {name}", t.tx("Abrir", "Open")) } else { format!("{} {name}", t.tx("Cartão", "Card")) };
                                if ui::button(ui, &label, true).clicked() {
                                    self.open = Some((id.clone(), kind, n));
                                    self.direct = false;
                                    self.frame = None;
                                }
                            }
                        }
                    }
                    if let Some((_, v)) = self.updates.iter().find(|u| u.0 == id)
                        && ui::button(ui, &format!("{} v{v}", t.t("hub.update")), !busy).clicked()
                    {
                        // the preview shows what the new version changes, with the button that updates
                        self.tab = Tab::Catalog;
                        self.online_preview(ui, id.clone(), t.lang);
                    }
                    if ui::button(ui, t.t("hub.uninstall"), !busy && (sys::elevated() || !l.hub.undo_needs_admin(&r))).clicked() {
                        self.remove = Some(r.clone());
                    }
                });
                if !sys::elevated() && l.hub.undo_needs_admin(&r) {
                    ui::admin_gate(ui, t, "presets");
                }
            }));
        }
    }

    fn file(&mut self, ui: &mut Ui, t: &I18n, l: &Live) {
        let lang = t.lang;
        let mut read = None;
        ui.horizontal_wrapped(|ui| {
            if ui::button(ui, t.t("hub.open"), true).clicked()
                && let Some(f) = rfd::FileDialog::new().add_filter("DarkHub", &["json"]).pick_file()
            {
                // a file of any size is not read whole just to be refused
                let big = f.metadata().is_ok_and(|m| m.len() > 3 << 20);
                read = Some(if big { Err(say!("Pacote maior que 2 MB.", "Package larger than 2 MB.")) } else { std::fs::read_to_string(&f).map_err(Say::from) });
            }
            if ui::button(ui, t.t("hub.paste"), true).clicked() {
                self.paste = Some(String::new());
            }
            if ui::button(ui, t.t("hub.exportMine"), true).clicked() {
                self.export = Some((t.t("hub.myPc").into(), String::new(), None));
            }
        });
        if let Some(p) = &mut self.paste {
            ui::help(ui, t.t("hub.pasteHint"));
            let r = egui::ScrollArea::vertical().id_salt("hub-paste").max_height(220.0).show(ui, |ui| ui.add(TextEdit::multiline(p).code_editor().desired_rows(8).desired_width(f32::INFINITY))).inner;
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, t.t("hub.paste")));
            let (go, no) = ui.horizontal(|ui| (ui::button(ui, t.t("hub.check"), !p.trim().is_empty()).clicked(), ui::button(ui, t.t("hub.cancel"), true).clicked())).inner;
            if go {
                read = Some(Ok(std::mem::take(p)));
            }
            if go || no {
                self.paste = None;
            }
        }
        match read.map(|r| r.and_then(|s| model::parse(&s))) {
            Some(Ok(p)) => self.inspect(ui, p, lang),
            Some(Err(e)) => self.msg = Some(Err(e)),
            None => {}
        }
        if let Some(mut e) = self.export.take() {
            let (name, github, text) = &mut e;
            let (mut go, mut close, mut open, mut save) = (false, false, false, false);
            ui::card(ui, |ui| {
                ui::section(ui, t.t("hub.exportTitle"));
                ui::help(ui, t.t("hub.exportHint"));
                let a = ui.label(t.t("hub.exportName"));
                ui.add(TextEdit::singleline(name).char_limit(60)).labelled_by(a.id);
                let a = ui.label(t.t("hub.exportGithub"));
                ui.add(TextEdit::singleline(github).char_limit(39)).labelled_by(a.id);
                ui::help(ui, t.tx("Opcional. Só é preciso para publicar no Hub.", "Optional. Only needed to publish on the Hub."));
                if let Some(s) = text {
                    egui::ScrollArea::vertical().id_salt("hub-export").max_height(220.0).show(ui, |ui| ui.add(TextEdit::multiline(&mut s.as_str()).code_editor().desired_width(f32::INFINITY)));
                }
                ui.horizontal_wrapped(|ui| {
                    go = ui::button(ui, t.t("hub.generate"), !self.work.running()).clicked();
                    if let Some(s) = text {
                        if ui::button(ui, t.t("hub.copy"), true).clicked() {
                            ui.ctx().copy_text(s.clone());
                        }
                        save = ui::button(ui, t.t("hub.saveFile"), true).clicked();
                        open = ui::button(ui, t.t("hub.openAsPackage"), true).clicked();
                        if matches!(self.online, Some(Ok(_))) && !github.trim().is_empty() && ui::button(ui, t.t("hub.publish"), true).clicked() {
                            sys::open_url(&format!("{}/publish", l.hub.server().url));
                        }
                    }
                    close = ui::button(ui, t.t("hub.close"), true).clicked();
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
                    self.save(&p);
                } else if open {
                    self.inspect(ui, p, lang);
                }
            }
            if !close {
                self.export = Some(e);
            }
        }
        ui.collapsing(t.tx("Desenvolver uma extensão", "Develop an extension"), |ui| {
            ui::help(ui, t.t("ext.devHint"));
            if ui::button(ui, t.t("ext.devLoad"), !self.work.running()).clicked()
                && let Some(f) = rfd::FileDialog::new().pick_folder()
            {
                let f = f.display().to_string();
                self.run(ui, move |h| Got::Done(h.dev_load(&f, true).map(|_| say!("Extensão carregada. Ela recarrega sozinha quando um arquivo muda.", "Extension loaded. It reloads by itself when a file changes."))));
            }
            let mut stop = None;
            for (f, e) in lock(&l.hub.dev).iter() {
                ui.horizontal(|ui| {
                    ui.label(f);
                    if ui::button(ui, t.t("ext.devStop"), true).clicked() {
                        stop = Some(f.clone());
                    }
                });
                if let Some(e) = e {
                    ui.label(RichText::new(e.of(t)).color(P.warn));
                }
            }
            if let Some(f) = stop
                && let Err(e) = l.hub.dev_drop(&f)
            {
                self.msg = Some(Err(e));
            }
        });
    }

    fn ai(&mut self, ui: &mut Ui, t: &I18n, l: &Live) {
        let m = &l.mcp;
        ui::card(ui, |ui| {
            ui::section(ui, t.t("hub.mcp.title"));
            ui::help(ui, t.t("hub.mcp.hint"));
            let mut on = lock(&m.on).is_some();
            if dh_core::ui::check(ui, &mut on, t.t("hub.mcp.enable")).changed() {
                m.set(on);
            }
            ui.label(if on { format!("{} {}", t.t("hub.mcp.running"), m.url()) } else { t.t("hub.mcp.stopped").into() });
            if let Some(e) = &*lock(&m.error) {
                ui::notice(ui, P.bad, e.of(t));
            }
            ui::help(ui, t.t("hub.mcp.tools"));
        });
        ui::card(ui, |ui| {
            let line = |token: &str| format!("claude mcp add --transport http darkhub {} --header \"Authorization: Bearer {token}\"", m.url());
            let show = |ui: &mut Ui, s: &str| ui.add(egui::Label::new(RichText::new(s).font(dh_core::theme::mono(12.0)).color(P.soft)).wrap());
            ui::section(ui, "Claude Code");
            let shown = if self.token { m.token() } else { "<token>".into() };
            show(ui, &line(&shown));
            ui.horizontal_wrapped(|ui| {
                if ui::button(ui, t.t("hub.copy"), true).clicked() {
                    ui.ctx().copy_text(line(&m.token()));
                }
                if ui::button(ui, t.t(if self.token { "hub.mcp.hideToken" } else { "hub.mcp.showToken" }), true).clicked() {
                    self.token = !self.token;
                }
                if ui::button(ui, t.t("hub.mcp.regen"), true).clicked() {
                    self.ask_token = true;
                }
            });
            ui.add_space(8.0);
            ui::section(ui, "Claude Desktop");
            let bridge = sys::bundled("electron/services/DarkHub.Mcp.exe");
            let c = serde_json::to_string_pretty(&json!({ "mcpServers": { "darkhub": { "command": bridge, "args": ["--config", m.file()] } } })).expect("plain data");
            show(ui, &c);
            if ui::button(ui, t.tx("Copiar configuração", "Copy configuration"), true).clicked() {
                ui.ctx().copy_text(c);
            }
        });
    }

    /// Before the old token stops working.
    fn token_question(&mut self, ui: &Ui, t: &I18n, l: &Live) {
        if self.ask_token && let Some(yes) = ui::confirm(ui.ctx(), t, "hub-token", &format!("{}?", t.t("hub.mcp.regen")), t.tx("Os assistentes já conectados param de funcionar até receberem o token novo.", "Assistants that are already connected stop working until they get the new token."), t.t("hub.mcp.regen")) {
            self.ask_token = false;
            if yes {
                l.mcp.renew();
            }
        }
    }

    /// An open extension takes the whole page.
    fn extension(&mut self, ui: &mut Ui, cx: &mut Cx, l: &Live) {
        let t = cx.t;
        let Some((id, kind, n)) = self.open.clone() else { return };
        let Some(r) = self.list.1.iter().find(|r| r.pkg["id"] == id.as_str()) else {
            self.open = None;
            return;
        };
        ui::title(ui, &model::text(&r.pkg["name"], t.lang), &model::text(&r.pkg["contributes"][kind][n]["title"], t.lang));
        let mut back = false;
        ui.horizontal(|ui| {
            back = !self.direct && ui::button(ui, t.tx("Voltar", "Back"), true).clicked();
            if ui::button(ui, t.t("ext.reload"), true).clicked() {
                self.frame = None;
            }
        });
        ui.collapsing(t.t("ext.console"), |ui| {
            let logs = lock(&l.hub.logs);
            let all = logs.get(&id).map_or(&[][..], |l| &l[..]);
            if all.is_empty() {
                ui::help(ui, t.t("ext.consoleEmpty"));
            }
            egui::ScrollArea::vertical().max_height(160.0).stick_to_bottom(true).show(ui, |ui| {
                for (level, s) in all {
                    ui.label(RichText::new(s).font(dh_core::theme::mono(12.0)).color(match *level {
                        "error" => P.bad,
                        "warn" => P.warn,
                        _ => P.soft,
                    }));
                }
            });
        });
        if back {
            (self.open, self.frame) = (None, None);
            return;
        }
        let f = self.frame.get_or_insert_with(|| Frame::open(ui.ctx(), &l.hub, &id, kind, n, t.lang));
        let f = match f {
            Ok(f) => f,
            Err(e) => return ui::notice(ui, P.bad, &format!("{}: {e}", t.t("ext.loadError"))),
        };
        if f.sensors() {
            *lock(&l.hub.sensors) = ext::readings(&cx.sensors.snapshot());
        }
        f.deliver();
        if let Some(e) = f.web.failed() {
            ui::notice(ui, P.bad, &format!("{}: {e}", t.t("ext.loadError")));
        }
        let size = vec2(ui.available_width(), (ui.clip_rect().bottom() - ui.cursor().top() - 24.0).max(320.0));
        let (at, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        f.web.place(ui.ctx(), at);
        f.wishes(cx);
    }
}

/// The form every package id has; anything else in a link is ignored.
fn package_id(s: &str) -> bool {
    let part = |p: &str, max: usize| (2..=max).contains(&p.len()) && !p.starts_with('-') && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    s.split_once('.').is_some_and(|(a, b)| part(a, 39) && part(b, 63))
}
/// One package in a list. Clicked?
fn item(ui: &mut Ui, t: &I18n, p: &Value, note: &str, installed: bool) -> bool {
    let name = model::text(&p["name"], t.lang);
    ui::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_width(ui.available_width());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui::button(ui, t.tx("Ver", "View"), true);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {name}", t.tx("Ver", "View"))));
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&name).color(P.strong));
                        ui.label(RichText::new(note).color(P.muted).size(12.5));
                        if installed {
                            ui.label(RichText::new(t.t("hub.isInstalled")).color(P.ok).size(12.5));
                        }
                    });
                    ui::help(ui, &model::text(&p["description"], t.lang));
                });
                r.clicked()
            }).inner
        }).inner
    })
}

/// The app is closing: the browsers of the dashboard go before their window.
impl Drop for Page {
    fn drop(&mut self) {
        (super::WIDGETS.hidden)();
    }
}
impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        begin(ctx);
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.frame = None;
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
            ui::title(ui, t.t("hub.title"), t.t("hub.subtitle"));
            dh_core::ui::spinner(ui);
            return;
        };
        if self.own.is_empty() {
            self.own = SHIPPED.iter().map(|s| model::parse(s.1).unwrap_or_default()).chain(ext::shipped()).collect();
        }
        self.answers(ui, l);
        match self.want.take() {
            Some(Want::Screen(s)) => {
                self.open = super::widgets::screens(&self.list.1).find(|x| x.0 == s).map(|x| (x.1.to_string(), "pages", x.2));
                (self.frame, self.direct) = (None, self.open.is_some());
                if self.open.is_none() {
                    self.msg = Some(Err(t.t("ext.notInstalled").to_string().into()));
                }
            }
            // one thing at a time: an installation in progress ends first
            Some(w @ Want::Preview(_)) if self.work.running() => self.want = Some(w),
            Some(Want::Preview(id)) => {
                (self.open, self.frame, self.view, self.tab) = (None, None, None, Tab::Catalog);
                self.online_preview(ui, id, t.lang);
            }
            None => {}
        }
        if self.open.is_some() {
            return self.extension(ui, cx, l);
        }
        ui::title(ui, t.t("hub.title"), t.t("hub.subtitle"));
        ui::tabs(ui, &mut self.tab, &[(Tab::Catalog, t.t("hub.tab.catalog")), (Tab::Installed, t.t("hub.tab.installed")), (Tab::File, t.t("hub.tab.file")), (Tab::Ai, t.t("hub.tab.ai"))]);
        ui.add_space(6.0);
        match &self.msg {
            Some(Ok(m)) => ui::notice(ui, P.ok, m.of(t)),
            Some(Err(m)) => ui::notice(ui, P.bad, m.of(t)),
            None => {}
        }
        if self.work.running() && self.view.is_none() {
            ui.horizontal(|ui| (dh_core::ui::spinner(ui), ui.label(t.t("hub.reading"))));
        }
        if matches!(self.tab, Tab::Catalog | Tab::File) {
            self.package(ui, t, l);
        }
        match self.tab {
            Tab::Catalog => self.catalog(ui, t, l),
            Tab::Installed => self.installed(ui, t, l),
            Tab::File => self.file(ui, t, l),
            Tab::Ai => self.ai(ui, t, l),
        }
        self.token_question(ui, t, l);
        if let Some(r) = &self.remove {
            let name = model::text(&r.pkg["name"], t.lang);
            let text = if r.is_ext() { t.tx("A extensão e os dados que ela guardou são apagados. Isso não tem volta.", "The extension and the data it kept are deleted. There is no way back.").to_string() } else { format!("{} {}", r.undo.len(), t.tx("mudanças voltam ao valor de antes do pacote.", "changes go back to the value before the package.")) };
            let text = super::import::lost_note(&r.lost).map_or(text.clone(), |l| format!("{text}\n{}", l.of(t)));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "hub-remove", &format!("{} {name}?", t.tx("Remover", "Remove")), &text, t.t("hub.uninstall")) {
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

    /// A question shows what would change, and only the button says yes.
    #[test]
    fn questions_need_a_click() {
        let (h, _) = super::super::test_hub("ask");
        let p = h.inspect(&super::super::model::test_pkg(json!([{ "registry": { "path": r"HKCU\Software\DarkHubNativeTestX", "name": "abc", "type": "dword", "value": 5 } }])), false, Lang::En).unwrap_or_else(|e| panic!("{}", model::all(&e).en));
        for (click, want) in [(Some("hub.mcp.allow"), Some(true)), (Some("hub.mcp.deny"), Some(false)), (None, Some(false))] {
            let a = super::super::Ask { who: "Claude".into(), title: "Install Teste".to_string().into(), preview: Some(p.clone()), answer: std::sync::mpsc::channel().0, over: Default::default() };
            let mut s = Harness::builder().with_size([800.0, 600.0]).build_ui_state(move |ui, (got, ready): &mut (Option<bool>, bool)| {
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
            match click {
                Some(k) => s.get_by_label(I18n::new(Lang::En).t(k)).click(),
                None => s.key_press(egui::Key::Escape),
            }
            s.run_steps(3);
            assert_eq!(s.state().0, want, "{click:?}");
        }
    }
}
