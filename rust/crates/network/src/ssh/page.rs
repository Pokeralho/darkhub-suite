//! The SSH screen: what it remembers, the strip of open tabs and what came back from other threads. The parts are drawn in
//! `hosts`, `parts`, `terminal` and `forms`.
use super::conn::*;
use super::files::{Editor, Files};
use super::forms::{Form, Question};
use super::look::{Looks, Seen};
use super::term::View;
use super::vault::*;
use crate::{Say, bits, say};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Background, Cx, motion, settings};
use eframe::egui::{self, Color32, Key, Modifiers, Rect, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum Part {
    #[default]
    Hosts,
    Keys,
    Snippets,
    Tunnels,
    Known,
    Look,
}

pub(super) struct Pane {
    pub s: Session,
    pub v: View,
    pub id: u64,
}
pub(super) struct Term {
    pub panes: Vec<Pane>,
    pub focus: usize,
    pub stacked: bool,
    /// Typing goes to every pane.
    pub all: bool,
    pub line: String,
    /// Commands sent from the box, only in memory: they may contain passwords.
    pub past: Vec<String>,
    pub at: Option<usize>,
    /// What was being written when the arrows left it.
    pub draft: String,
    pub snippets: bool,
}
pub(super) enum Tab {
    Term(Term),
    Files(Box<Files>),
    Editor(Box<Editor>),
}

type Change = Box<dyn FnOnce(&mut Vault) -> Result<(), Say> + Send>;
/// Writes the vault away from the window, one change after the other.
struct Writer {
    to: mpsc::Sender<Change>,
    done: mpsc::Receiver<Result<(), Say>>,
    then: VecDeque<Box<dyn FnOnce(&mut Ssh, bool)>>,
    thread: std::thread::JoinHandle<()>,
}
impl Writer {
    fn new(store: Arc<Store>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (to, work) = mpsc::channel::<Change>();
        let (tx, done) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for f in work {
                let _ = tx.send(store.change(f));
                wake();
            }
        });
        Self { to, done, then: VecDeque::new(), thread }
    }
}

/// What the first reading of the vault brings.
struct Loaded {
    env: Env,
    said: Option<Result<Say, Say>>,
    other: bool,
    tunnels: HashMap<String, Running>,
    font: Option<(&'static str, Vec<u8>)>,
    fonts: Vec<&'static str>,
    openssh: usize,
    putty: usize,
}

pub struct Ssh {
    file: PathBuf,
    pub(super) electron: PathBuf,
    pub(super) env: Option<Env>,
    load: Job<Loaded>,
    writer: Option<Writer>,
    /// The Electron edition has a vault that did not come by itself.
    pub(super) other: bool,
    pub(super) bring: Job<Option<Result<Say, Say>>>,
    pub(super) part: Part,
    pub(super) tabs: Vec<Tab>,
    /// 0 is what is saved.
    pub(super) active: usize,
    /// The strip follows the tab that was just opened.
    reveal: bool,
    pub(super) form: Option<Form>,
    /// The form was opened now: its first field gets the keyboard.
    pub(super) fresh: bool,
    /// The form was sent to be written: it stays, without answering, until that ended.
    pub(super) saving: bool,
    pub(super) question: Option<Question>,
    pub(super) msg: Option<Result<Say, Say>>,
    pub(super) tunnels: HashMap<String, Running>,
    /// Those that were on when Settings turned them off.
    were: Vec<String>,
    pub(super) looks: Looks,
    pub(super) search: String,
    pub(super) answer: Vec<String>,
    pub(super) keep_password: bool,
    pub(super) asked: u64,
    pub(super) ports: Job<Vec<(String, String)>>,
    pub(super) newkey: Job<Result<(String, String, String), Say>>,
    /// From where, what there is, and whether that file sends to others.
    pub(super) config: Job<Result<(&'static str, Vec<Host>, bool), Say>>,
    pub(super) picked: ui::Ask<Result<String, Say>>,
    /// Ready to be drawn with, and those that count from the next pass on.
    fonts: Vec<&'static str>,
    coming: Vec<&'static str>,
    font: Job<Option<(&'static str, Vec<u8>)>>,
    /// Fonts of Windows that are on this PC.
    pub(super) here: Vec<&'static str>,
    /// Servers known to OpenSSH and PuTTY when DarkHub started.
    pub(super) found: (usize, usize),
    /// How the terminal looks, while it is being changed: written when the person stops.
    pub(super) draft: Option<(TermSettings, Instant)>,
    /// `--shot`: a form to open once the vault is there.
    open: Option<String>,
}

impl Default for Ssh {
    fn default() -> Self {
        Self::at(settings::data_dir().join("ssh-vault.json"), settings::electron_dir())
    }
}

pub(super) const FONTS: [(&str, &str); 7] = [("Cascadia Mono", "CascadiaMono.ttf"), ("Cascadia Code", "CascadiaCode.ttf"), ("Consolas", "consola.ttf"), ("Courier New", "cour.ttf"), ("Lucida Console", "lucon.ttf"), ("JetBrains Mono", "JetBrainsMono-Regular.ttf"), ("Fira Code", "FiraCode-Regular.ttf")];

pub(super) fn next_id() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, Relaxed)
}

/// Copies the vault of the Electron edition into this one. `None` when there is none.
pub(super) fn bring(s: &Store, old: &std::path::Path) -> Option<Result<Say, Say>> {
    let mut got = None;
    let r = s.change(|v| {
        got = import_electron(v, old)?;
        v.imported = got.is_some();
        if got.is_none() { Err(String::new().into()) } else { Ok(()) } // nothing there: no file is written
    });
    match (r, got) {
        (Ok(()), Some((n, 0))) => Some(Ok(say!("{} servidores trazidos da edição Electron. O cofre de lá não foi alterado.", "{} servers brought from the Electron edition. Its vault was not changed.", n))),
        (Ok(()), Some((n, lost))) => Some(Err(say!("{} servidores trazidos da edição Electron, mas {} senhas ou chaves não puderam ser abertas: digite-as de novo em Senhas e chaves.", "{} servers brought from the Electron edition, but {} passwords or keys could not be opened: type them again in Passwords and keys.", n, lost))),
        (Err(e), _) if e != String::new().into() => Some(Err(e)),
        _ => None,
    }
}

fn read_font(name: &str) -> Option<(&'static str, Vec<u8>)> {
    let (n, f) = FONTS.iter().find(|f| f.0 == name)?;
    Some((n, std::fs::read(font_file(f)?).ok()?))
}
fn font_file(name: &str) -> Option<PathBuf> {
    let user = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Fonts"));
    let win = std::env::var_os("SystemRoot").map(|d| PathBuf::from(d).join("Fonts"));
    [win, user].into_iter().flatten().map(|d| d.join(name)).find(|f| f.is_file())
}

impl Ssh {
    pub(super) fn at(file: PathBuf, electron: PathBuf) -> Self {
        Self {
            file,
            electron,
            env: None,
            load: Job::default(),
            writer: None,
            other: false,
            bring: Job::default(),
            part: Part::Hosts,
            tabs: vec![],
            active: 0,
            reveal: false,
            form: None,
            fresh: false,
            saving: false,
            question: None,
            msg: None,
            tunnels: HashMap::new(),
            were: vec![],
            looks: Looks::default(),
            search: String::new(),
            answer: vec![],
            keep_password: false,
            asked: 0,
            ports: Job::default(),
            newkey: Job::default(),
            config: Job::default(),
            picked: ui::Ask::default(),
            fonts: vec![],
            coming: vec![],
            font: Job::default(),
            here: vec![],
            found: (0, 0),
            draft: None,
            open: None,
        }
    }

    /// Reads the vault, bringing the Electron one the first time. `auto`: DarkHub just started, and so do the tunnels that
    /// are meant to: nobody has to open this page for them.
    fn load(&mut self, ctx: &egui::Context, auto: bool) {
        let (file, old) = (self.file.clone(), self.electron.clone());
        let wake = { let c = ctx.clone(); move || c.request_repaint_of(egui::ViewportId::ROOT) };
        self.load.start(ctx, move || {
            let s = Store::open(file.clone());
            // a vault already in use is only joined with the other when the user asks
            let said = if s.vault().imported || s.locked.is_some() || !s.vault().is_empty() { None } else { bring(&s, &old) };
            let v = s.vault();
            let other = s.locked.is_none() && !v.imported && old.join("ssh-vault.json").is_file();
            let env = Env { store: Arc::new(s), asks: Default::default(), wake: Arc::new(wake), logs: file.with_file_name("ssh-logs"), interactive: true };
            let alone = Env { interactive: false, ..env.clone() };
            let tunnels = v.tunnels.iter().filter(|t| auto && t.auto_start).map(|t| (t.id.clone(), start_tunnel(&alone, t.clone()))).collect();
            // what else there is to bring only matters while there is nothing here
            let (openssh, putty) = if v.hosts.is_empty() { (ssh_config().map_or(0, |l| l.0.len()), super::vault::putty().len()) } else { (0, 0) };
            Loaded { said, other, tunnels, font: read_font(&v.settings.terminal.font), fonts: FONTS.iter().filter(|f| font_file(f.1).is_some()).map(|f| f.0).collect(), openssh, putty, env }
        });
    }
    fn ready(&mut self, ctx: &egui::Context) -> bool {
        if self.env.is_some() {
            return true;
        }
        match self.load.poll() {
            Some(Ok(l)) => {
                self.msg = l.said;
                self.other = l.other;
                self.tunnels = l.tunnels;
                self.here = l.fonts;
                self.found = (l.openssh, l.putty);
                self.install(ctx, l.font);
                self.writer = Some(Writer::new(l.env.store.clone(), l.env.wake.clone()));
                self.env = Some(l.env);
                return true;
            }
            _ if !self.load.running() => self.load(ctx, false),
            _ => {}
        }
        false
    }
    pub(super) fn env(&self) -> &Env {
        self.env.as_ref().expect("checked by ready")
    }
    /// Changes the vault on another thread, and shows what went wrong. `then` hears if it was saved.
    pub(super) fn change(&mut self, f: impl FnOnce(&mut Vault) -> Result<(), Say> + Send + 'static, then: impl FnOnce(&mut Ssh, bool) + 'static) {
        if let Some(w) = &mut self.writer
            && w.to.send(Box::new(f)).is_ok()
        {
            w.then.push_back(Box::new(then));
        }
    }
    pub(super) fn ask(&mut self, ask: String, text: &str, action: &str, yes: impl FnOnce(&mut Ssh) + 'static) {
        self.question = Some(Question { ask, text: text.into(), action: action.into(), yes: Box::new(yes) });
    }
    pub(super) fn open_form(&mut self, f: Form) {
        self.form = Some(f);
        self.picked = ui::Ask::default(); // the file is for the form that asked for it
        self.fresh = true;
        self.saving = false;
        self.msg = None;
    }

    /// A font of Windows for the terminal, once. It can be drawn with from the next pass on.
    fn install(&mut self, ctx: &egui::Context, font: Option<(&'static str, Vec<u8>)>) {
        use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
        if let Some((n, b)) = font.filter(|f| !self.fonts.contains(&f.0) && !self.coming.contains(&f.0)) {
            let family = vec![InsertFontFamily { family: egui::FontFamily::Name(n.into()), priority: FontPriority::Highest }];
            ctx.add_font(FontInsert::new(n, egui::FontData::from_owned(b), family));
            self.coming.push(n);
            ctx.request_repaint();
        }
    }
    /// How the terminal looks now, with the font only when it is ready.
    pub(super) fn looks_now(&mut self, ctx: &egui::Context, v: &Vault) -> TermSettings {
        let mut s = self.draft.as_ref().map_or_else(|| v.settings.terminal.clone(), |d| d.0.clone());
        if !s.font.is_empty() && !self.fonts.contains(&s.font.as_str()) {
            if self.here.contains(&s.font.as_str()) && !self.coming.contains(&s.font.as_str()) && !self.font.running() {
                let n = s.font.clone();
                self.font.start(ctx, move || read_font(&n));
            }
            s.font.clear();
        }
        s
    }

    fn tab(&mut self, t: Tab) {
        self.tabs.push(t);
        self.active = self.tabs.len();
        self.reveal = true;
    }
    pub(super) fn term_tab(&mut self, s: Session) {
        self.tab(Tab::Term(Term { panes: vec![Pane { s, v: View::default(), id: next_id() }], focus: 0, stacked: false, all: false, line: String::new(), past: vec![], at: None, draft: String::new(), snippets: false }));
    }
    pub(super) fn files_tab(&mut self, f: Files) {
        self.tab(Tab::Files(Box::new(f)));
    }
    /// One that did not start is in the list, with its reason, and is not on.
    fn tunnels_on(&self) -> usize {
        self.tunnels.values().filter(|r| !matches!(*crate::lock(&r.status), TunStatus::Failed(_))).count()
    }
    pub(super) fn sessions(&self) -> impl Iterator<Item = &Pane> {
        self.tabs.iter().filter_map(|t| if let Tab::Term(t) = t { Some(&t.panes) } else { None }).flatten()
    }
    /// Is there room for one more?
    pub(super) fn room(&mut self) -> bool {
        let yes = self.sessions().count() < 48;
        if !yes {
            self.msg = Some(Err(say!("São 48 sessões abertas, o limite. Feche alguma.", "48 sessions are open, the limit. Close one.")));
        }
        yes
    }
    /// `beside`: in the open terminal; true puts it below.
    pub(super) fn connect(&mut self, h: Host, beside: Option<bool>) {
        if !self.room() {
            return;
        }
        let s = Session::ssh(self.env(), h);
        match (beside, self.active.checked_sub(1).and_then(|i| self.tabs.get_mut(i))) {
            (Some(stacked), Some(Tab::Term(t))) if t.panes.len() < 4 => {
                t.stacked = stacked;
                t.panes.push(Pane { s, v: View::default(), id: next_id() });
                t.focus = t.panes.len() - 1;
            }
            _ => self.term_tab(s),
        }
    }

    fn remove(&mut self, i: usize) {
        self.tabs.remove(i);
        self.active = if self.active > i + 1 || self.active > self.tabs.len() { self.active - 1 } else { self.active };
    }
    fn close(&mut self, i: usize, t: &I18n) {
        let v = self.env().vault();
        let (ask, text) = match &self.tabs[i] {
            Tab::Editor(e) if e.dirty() => (t.t("ssh.ed.confirmClose").replace("{n}", &e.title()), ""),
            Tab::Term(x) if v.settings.terminal.confirm_close && x.panes.iter().any(|p| p.s.live()) => (t.t("ssh.term.confirmClose").to_string(), ""),
            Tab::Files(f) if f.busy() || f.watching() => (
                t.tx("Fechar esta aba de arquivos?", "Close this files tab?").to_string(),
                match (f.busy(), f.watching()) {
                    (true, false) => t.tx("As transferências em andamento são canceladas.", "The transfers in progress are cancelled."),
                    (false, _) => t.tx("O que você salvar nos programas do Windows deixa de ir para o servidor.", "What you save in the Windows programs stops going to the server."),
                    _ => t.tx("As transferências em andamento são canceladas, e o que você salvar nos programas do Windows deixa de ir para o servidor.", "The transfers in progress are cancelled, and what you save in the Windows programs stops going to the server."),
                },
            ),
            _ => return self.remove(i),
        };
        self.ask(ask, text, t.t("ssh.close"), move |me| me.remove(i));
    }

    pub(super) fn pane(&mut self, id: u64) -> Option<(&mut Term, usize)> {
        self.tabs.iter_mut().find_map(|t| match t {
            Tab::Term(x) => x.panes.iter().position(|p| p.id == id).map(|k| (x, k)),
            _ => None,
        })
    }

    /// What came back from other threads, and the shortcuts of the page.
    fn poll(&mut self, ctx: &egui::Context) {
        self.fonts.append(&mut self.coming);
        while let Some(r) = self.writer.as_ref().and_then(|w| w.done.try_recv().ok()) {
            let then = self.writer.as_mut().and_then(|w| w.then.pop_front());
            let ok = r.is_ok();
            if let Err(e) = r {
                self.msg = Some(Err(e));
            }
            if let Some(f) = then {
                f(self, ok);
            }
        }
        if self.draft.as_ref().is_some_and(|d| d.1.elapsed() > Duration::from_millis(400)) {
            self.keep_draft();
        }
        if let Some(Ok(f)) = self.font.poll() {
            match f {
                None => _ = self.msg.replace(Err(say!("Essa fonte não pôde ser lida.", "That font could not be read."))),
                f => self.install(ctx, f),
            }
        }
        if let Some(Ok(p)) = self.ports.poll() {
            let s = Serial { port: p.first().map(|p| p.0.clone()).unwrap_or_default(), ..Default::default() };
            self.open_form(Form::Serial(s, p));
        }
        if let Some(r) = self.bring.poll() {
            self.msg = r.unwrap_or_default();
            self.other = !self.env().vault().imported;
        }
        if let Some(r) = self.newkey.poll() {
            match r.unwrap_or_else(|_| Err(say!("A chave não foi criada.", "The key was not created."))) {
                Ok((label, key, pass)) => {
                    let c = Credential { label, kind: "ssh_key".into(), ..Default::default() };
                    let id = c.id.clone();
                    self.change(move |v| v.put_credential(c, &key, &pass), move |me, ok| {
                        if let Some(k) = me.env().vault().credential(&id).filter(|_| ok).map(|c| c.public_key.clone()) {
                            me.open_form(Form::PublicKey(k));
                        }
                    });
                }
                Err(e) => self.msg = Some(Err(e)),
            }
        }
        if let Some(r) = self.config.poll() {
            match r.unwrap_or_else(|_| Err(say!("A leitura parou.", "Reading stopped."))) {
                Ok((from, l, more)) => {
                    let mut a = add_config(&mut Vault::clone(&self.env().vault()), l.clone());
                    if more {
                        a.warn.insert(0, say!("O arquivo usa Include, e o DarkHub não lê os outros arquivos que ele cita. Os servidores de lá não estão nesta lista.", "The file uses Include, and DarkHub does not read the other files that it names. The servers of those are not in this list."));
                    }
                    self.open_form(Form::Import(from, l, a));
                }
                Err(e) => self.msg = Some(Err(e)),
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::T)) && self.form.is_none() {
            self.open_form(Form::Quick(String::new(), None, None));
        }
        let n = self.tabs.len() + 1;
        let (back, next) = ctx.input_mut(|i| (i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab), i.consume_key(Modifiers::CTRL, Key::Tab)));
        if back || next {
            self.active = (self.active + if back { n - 1 } else { 1 }) % n;
            self.reveal = true;
        }
    }
    /// Writes how the terminal looks, and tells it to what is open.
    fn keep_draft(&mut self) {
        let Some((s, _)) = self.draft.take() else { return };
        let ask = s.confirm_close;
        self.sessions().for_each(|p| p.s.keep.set(ask));
        self.tunnels.values().for_each(|r| r.keep.set(ask));
        let old = self.env().vault().settings.terminal.default_theme_id.clone();
        if old != s.default_theme_id {
            // the terminals that are open have a copy of their server
            let open = self.tabs.iter_mut().filter_map(|t| if let Tab::Term(t) = t { Some(&mut t.panes) } else { None }).flatten();
            open.filter_map(|p| p.s.host.as_mut()).filter(|h| h.theme_id == old).for_each(|h| h.theme_id.clear());
        }
        self.change(move |v| { v.set_terminal(s); Ok(()) }, |_, _| {});
    }

    /// What is open, always in the same place at the top. The first one is what is saved.
    fn strip(&mut self, ui: &mut Ui, t: &I18n) {
        let mut close = None;
        let reveal = std::mem::take(&mut self.reveal);
        let top = ui.cursor().min;
        ui.horizontal(|ui| {
            let wide = ui.available_width() - 38.0;
            egui::ScrollArea::horizontal().id_salt("ssh-tabs").max_width(wide).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if chip(ui, "LayoutGrid", t.tx("Servidores", "Servers"), None, self.active == 0, reveal, None) == Chip::Open {
                        self.active = 0;
                    }
                    for (i, x) in self.tabs.iter().enumerate() {
                        let (icon, name, light) = match x {
                            Tab::Term(x) => ("Terminal", x.panes.iter().map(|p| p.s.title.as_str()).collect::<Vec<_>>().join(" + "), Some(match x.panes.iter().map(|p| p.s.status()).min_by_key(|s| match s { Status::Closed(_) => 0, Status::Connecting => 1, Status::Open => 2 }) {
                                Some(Status::Open) => P.ok,
                                Some(Status::Connecting) => P.warn,
                                _ => P.faint,
                            })),
                            Tab::Files(f) => ("Folder", f.title().to_string(), None),
                            Tab::Editor(e) => ("FileText", e.title(), None),
                        };
                        let shut = t.t("ssh.tab.close").replace("{n}", &name);
                        match chip(ui, icon, &name, light, self.active == i + 1, reveal, Some(&shut)) {
                            Chip::Open => self.active = i + 1,
                            Chip::Close => close = Some(i),
                            Chip::Rest => {}
                        }
                    }
                });
            });
            if ui::icon_button(ui, "Plus", t.tx("Nova conexão (Ctrl+Shift+T)", "New connection (Ctrl+Shift+T)")).clicked() {
                self.open_form(Form::Quick(String::new(), None, None));
            }
        });
        let y = ui.cursor().top();
        ui.painter().hline(top.x..=ui.max_rect().right(), y, Stroke::new(1.0, P.line));
        ui.add_space(10.0);
        if let Some(i) = close {
            self.close(i, t);
        }
    }

    fn tunnel_env(&self) -> Env {
        self.env().clone()
    }
    pub(super) fn tunnel_on(&mut self, id: &str) {
        let env = self.tunnel_env();
        if let Some(t) = env.vault().tunnels.iter().find(|t| t.id == id) {
            self.tunnels.insert(id.into(), start_tunnel(&env, t.clone()));
        }
    }
}

#[derive(PartialEq)]
enum Chip {
    Rest,
    Open,
    Close,
}
/// One tab of the strip.
#[allow(clippy::too_many_arguments)]
fn chip(ui: &mut Ui, icon: &'static str, name: &str, light: Option<Color32>, on: bool, reveal: bool, close: Option<&str>) -> Chip {
    let c = if on { P.strong } else { P.soft };
    let g = ui::text_in(ui, name, if on { theme::medium(12.5) } else { egui::FontId::proportional(12.5) }, c, 170.0, 1);
    let x_room = if close.is_some() { 24.0 } else { 4.0 };
    let (r, resp) = ui.allocate_exact_size(vec2(34.0 + g.size().x + 8.0 + x_room, 32.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, name));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.contains_pointer() || resp.has_focus(), motion::FAST);
    let lit = motion::on(ui.ctx(), resp.id.with("on"), on, motion::BASE);
    let p = ui.painter();
    p.rect_filled(r, 8.0, P.raised.gamma_multiply((0.55 * hot).max(lit)));
    if resp.has_focus() {
        p.rect_stroke(r, 8.0, Stroke::new(1.0, P.corona), egui::StrokeKind::Inside);
    }
    let tint = ui::here(ui.ctx()).tint;
    p.hline(r.left() + 10.0..=r.left() + 10.0 + (r.width() - 20.0) * lit, r.bottom() - 1.0, Stroke::new(2.0, tint.gamma_multiply(lit)));
    ui::icon_at(ui, icon, pos2(r.left() + 18.0, r.center().y), 15.0, if on { tint } else { c.lerp_to_gamma(P.strong, hot) });
    if let Some(k) = light {
        p.circle_filled(pos2(r.left() + 25.0, r.center().y + 6.0), 4.5, if on { P.raised } else { P.panel });
        p.circle_filled(pos2(r.left() + 25.0, r.center().y + 6.0), 3.0, k);
    }
    p.galley(pos2(r.left() + 34.0, r.center().y - g.size().y / 2.0), g, c);
    let mut did = if resp.clicked() { Chip::Open } else { Chip::Rest };
    if let Some(n) = close {
        let at = Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(20.0, 20.0));
        let x = ui.interact(at, resp.id.with("x"), Sense::click()).on_hover_text(n);
        x.widget_info(|| WidgetInfo::labeled(Role::Button, true, n));
        if x.hovered() || x.has_focus() {
            ui.painter().rect_filled(at, 6.0, P.line_strong);
        }
        ui::icon_at(ui, "X", at.center(), 12.0, if x.hovered() || x.has_focus() { P.strong } else { P.muted.gamma_multiply(0.4 + 0.6 * hot.max(lit)) });
        if x.clicked() || resp.middle_clicked() {
            did = Chip::Close;
        }
    }
    if on && reveal {
        resp.scroll_to_me(None);
    }
    did
}

impl dh_core::Page for Ssh {
    fn start(&mut self, ctx: &egui::Context) {
        self.load(ctx, true);
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.looks.stop();
        if self.draft.is_some() {
            self.keep_draft();
        }
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let n = self.sessions().filter(|p| p.s.live()).count();
        match (n, self.tunnels_on()) {
            (0, 0) => None,
            (0, 1) => Some(t.tx("1 túnel ligado", "1 tunnel on").into()),
            (0, k) => Some(t.tx("{n} túneis ligados", "{n} tunnels on").replace("{n}", &k.to_string())),
            (1, _) => Some(t.tx("1 sessão aberta", "1 open session").into()),
            (k, _) => Some(t.tx("{n} sessões abertas", "{n} open sessions").replace("{n}", &k.to_string())),
        }.map(|s| (s, P.ok))
    }
    /// The tunnels: what goes on by itself with the window closed.
    fn background(&self, t: &I18n) -> Option<Background> {
        let v = self.env.as_ref()?.vault();
        let auto = v.tunnels.iter().filter(|t| t.auto_start).count();
        let on = self.tunnels_on();
        if on == 0 && auto == 0 && self.were.is_empty() {
            return None;
        }
        let line = match on {
            0 => t.tx("Túneis SSH que ligam com o DarkHub.", "SSH tunnels that start with DarkHub.").into(),
            1 => t.tx("1 túnel SSH ligado.", "1 SSH tunnel on.").into(),
            n => t.tx("{n} túneis SSH ligados.", "{n} SSH tunnels on.").replace("{n}", &n.to_string()),
        };
        Some(Background { on: on > 0, line })
    }
    fn set_background(&mut self, on: bool, _: &egui::Context) {
        if self.env.is_none() {
            return;
        }
        if !on {
            self.were = self.tunnels.drain().map(|(id, _)| id).collect();
            return;
        }
        let v = self.env().vault();
        let were = std::mem::take(&mut self.were);
        for t in v.tunnels.iter().filter(|t| if were.is_empty() { t.auto_start } else { were.contains(&t.id) }) {
            self.tunnel_on(&t.id);
        }
    }
    /// What was changed a moment ago is still being written.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        if self.draft.is_some() {
            self.keep_draft();
        }
        let Writer { to, thread, .. } = self.writer.take()?;
        drop(to);
        Some(Box::new(move || _ = thread.join()))
    }
    fn open_tab(&mut self, tab: &str) {
        self.part = match tab {
            "keys" => Part::Keys,
            "snippets" => Part::Snippets,
            "tunnels" => Part::Tunnels,
            "known" => Part::Known,
            "settings" => Part::Look,
            _ => Part::Hosts,
        };
        self.active = 0;
        self.open = Some(tab.into());
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        if !self.ready(&ctx) {
            ui::head(ui, t, |_| {});
            ui::skeleton(ui, vec2(ui.available_width().min(520.0), 36.0));
            ui.add_space(6.0);
            ui::grid(ui, 300.0, 6, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 118.0)));
            return;
        }
        if self.open.take().as_deref() == Some("host") {
            self.open_form(Form::host(self.new_host(&self.env().vault())));
        }
        self.poll(&ctx);
        if !self.tabs.is_empty() {
            self.strip(ui, t);
        }
        self.active = self.active.min(self.tabs.len());
        // an editor whose connection dropped goes on with a newer one to the same server
        if let Some(Tab::Editor(e)) = self.active.checked_sub(1).and_then(|i| self.tabs.get(i))
            && e.link().closed()
            && let Some(r) = self.tabs.iter().find_map(|x| if let Tab::Files(f) = x { f.alive(e.link()) } else { None })
            && let Some(Tab::Editor(e)) = self.tabs.get_mut(self.active - 1)
        {
            e.attach(r);
        }
        if self.active != 0 || self.part != Part::Hosts {
            self.looks.stop();
        }
        match self.active.checked_sub(1) {
            None => self.saved(ui, t),
            Some(i) => {
                if self.form.is_none() {
                    bits::said(ui, t, &mut self.msg);
                }
                match &mut self.tabs[i] {
                    Tab::Term(_) => self.terminal(ui, t, i),
                    Tab::Files(f) => {
                        f.show(ui, t);
                        if let Some(e) = f.edit.take().and_then(|p| f.editor(p, &ctx)) {
                            self.tab(Tab::Editor(Box::new(e)));
                        }
                    }
                    Tab::Editor(e) => e.show(ui, t),
                }
            }
        }
        self.forms(&ctx, t);
        if let Some(q) = self.question.take() {
            match ui::confirm(&ctx, t, "ssh-question", &q.ask, &q.text, &q.action) {
                Some(true) => (q.yes)(self),
                Some(false) => {}
                None => self.question = Some(q),
            }
        }
        self.prompts(&ctx, t);
    }
}

/// How a server is, by what is open to it and by the quiet question to its port.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Is {
    Connected,
    Connecting,
    There(u32),
    Silent,
    /// Behind another server, or not asked yet.
    Unknown,
}
pub(super) fn state(h: &Host, open: &[(String, Status)], seen: Option<Seen>) -> Is {
    let mine = |want: fn(&Status) -> bool| open.iter().any(|(id, s)| *id == h.id && want(s));
    if mine(|s| *s == Status::Open) {
        return Is::Connected;
    }
    if mine(|s| *s == Status::Connecting) {
        return Is::Connecting;
    }
    match seen {
        Some(Seen::There(ms, _)) => Is::There(ms),
        Some(Seen::Silent) => Is::Silent,
        _ => Is::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_of_a_server() {
        let h = |id: &str| Host { id: id.into(), hostname: "x".into(), ..Default::default() };
        let open = [("a".to_string(), Status::Closed(None)), ("a".to_string(), Status::Open), ("b".to_string(), Status::Connecting), ("c".to_string(), Status::Closed(None))];
        let seen = Some(Seen::There(12, None));
        assert_eq!(state(&h("a"), &open, Some(Seen::Silent)), Is::Connected, "an open session knows better than the question");
        assert_eq!(state(&h("b"), &open, seen.clone()), Is::Connecting);
        assert_eq!(state(&h("c"), &open, seen), Is::There(12), "a session that ended says nothing");
        assert_eq!(state(&h("d"), &open, Some(Seen::Silent)), Is::Silent);
        assert_eq!((state(&h("d"), &open, Some(Seen::Asking)), state(&h("d"), &open, None)), (Is::Unknown, Is::Unknown));
    }
}
