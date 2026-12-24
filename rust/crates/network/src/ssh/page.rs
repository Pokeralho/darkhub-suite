//! The SSH screen: vault, terminal tabs, prompts and forms.
use super::conn::*;
use super::files::{Editor, Files, password};
use super::term::{self, View};
use super::vault::*;
use crate::{Say, lock, say};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, settings, sys};
use eframe::egui::{self, Key, Modifiers, RichText, TextEdit, Ui, vec2};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Default)]
enum Part {
    #[default]
    Hosts,
    Keys,
    Snippets,
    Tunnels,
    Known,
}

struct Pane {
    s: Session,
    v: View,
    id: u64,
}
struct Term {
    panes: Vec<Pane>,
    focus: usize,
    stacked: bool,
    /// Typing goes to every pane.
    all: bool,
    line: String,
    /// Commands sent from the box, only in memory: they may contain passwords.
    past: Vec<String>,
    at: Option<usize>,
    snippets: bool,
}
enum Tab {
    Term(Term),
    Files(Box<Files>),
    Editor(Box<Editor>),
}

enum Form {
    Host(Host, String),
    Key(Credential, String, String),
    NewKey { label: String, rsa: bool, pass: String },
    PublicKey(String),
    Snippet(Snippet),
    Tunnel(Tunnel),
    /// A new group (false) or snippet package (true).
    Name(bool, String),
    /// `Some`: beside the open terminal; true puts it below.
    Quick(String, Option<bool>),
    Serial(Serial, Vec<(String, String)>),
    Settings(TermSettings),
    Run(Snippet, Vec<(String, String)>, Vec<u64>),
    Import(Vec<Host>, Added),
    Paste(u64, String),
}

struct Question {
    ask: String,
    text: String,
    action: String,
    yes: Box<dyn FnOnce(&mut Ssh)>,
}

pub struct Ssh {
    file: PathBuf,
    electron: PathBuf,
    env: Option<Env>,
    load: Job<(Store, Option<Result<Say, Say>>)>,
    auto: bool,
    /// The Electron edition has a vault that did not come by itself.
    other: bool,
    bring: Job<Option<Result<Say, Say>>>,
    part: Part,
    tabs: Vec<Tab>,
    /// 0 is the vault.
    active: usize,
    form: Option<Form>,
    question: Option<Question>,
    msg: Option<Result<Say, Say>>,
    tunnels: HashMap<String, Running>,
    search: String,
    answer: Vec<String>,
    asked: u64,
    ports: Job<Vec<(String, String)>>,
    newkey: Job<Result<(String, String, String), Say>>,
    config: Job<Result<Vec<Host>, Say>>,
    fonts: Vec<String>,
    /// `--shot`: a form to open once the vault is there.
    open: Option<String>,
}

impl Default for Ssh {
    fn default() -> Self {
        Self::at(settings::data_dir().join("ssh-vault.json"), settings::electron_dir())
    }
}

const FONTS: [(&str, &str); 7] = [("Cascadia Mono", "CascadiaMono.ttf"), ("Cascadia Code", "CascadiaCode.ttf"), ("Consolas", "consola.ttf"), ("Courier New", "cour.ttf"), ("Lucida Console", "lucon.ttf"), ("JetBrains Mono", "JetBrainsMono-Regular.ttf"), ("Fira Code", "FiraCode-Regular.ttf")];

fn next_id() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, Relaxed)
}

/// Copies the vault of the Electron edition into this one. `None` when there is none.
fn bring(s: &mut Store, old: &std::path::Path) -> Option<Result<Say, Say>> {
    let mut got = None;
    let r = s.change(|v| {
        got = import_electron(v, old)?;
        v.imported = got.is_some();
        if got.is_none() { Err(String::new().into()) } else { Ok(()) } // nothing there: no file is written
    });
    match (r, got) {
        (Ok(()), Some((n, 0))) => Some(Ok(say!("{} hosts trazidos da edição Electron. O cofre de lá não foi alterado.", "{} hosts brought from the Electron edition. Its vault was not changed.", n))),
        (Ok(()), Some((n, lost))) => Some(Err(say!("{} hosts trazidos da edição Electron, mas {} senhas ou chaves não puderam ser abertas: digite-as de novo em Senhas e chaves.", "{} hosts brought from the Electron edition, but {} passwords or keys could not be opened: type them again in Passwords and keys.", n, lost))),
        (Err(e), _) if e != String::new().into() => Some(Err(e)),
        _ => None,
    }
}

impl Ssh {
    pub(super) fn at(file: PathBuf, electron: PathBuf) -> Self {
        Self {
            file,
            electron,
            env: None,
            load: Job::default(),
            auto: false,
            other: false,
            bring: Job::default(),
            part: Part::Hosts,
            tabs: vec![],
            active: 0,
            form: None,
            question: None,
            msg: None,
            tunnels: HashMap::new(),
            search: String::new(),
            answer: vec![],
            asked: 0,
            ports: Job::default(),
            newkey: Job::default(),
            config: Job::default(),
            fonts: vec![],
            open: None,
        }
    }

    /// Reads the vault, bringing the Electron one the first time.
    fn load(&mut self, ctx: &egui::Context) {
        let (file, old) = (self.file.clone(), self.electron.clone());
        self.load.start(ctx, move || {
            let mut s = Store::open(file);
            // a vault already in use is only joined with the other when the user asks
            let m = if s.v.imported || s.locked.is_some() || !s.v.is_empty() { None } else { bring(&mut s, &old) };
            (s, m)
        });
    }

    fn ready(&mut self, ctx: &egui::Context) -> bool {
        if self.env.is_some() {
            return true;
        }
        if let Some(Ok((s, m))) = self.load.poll() {
            self.msg = s.locked.clone().map(Err).or(m);
            self.other = s.locked.is_none() && !s.v.imported && self.electron.join("ssh-vault.json").is_file();
            let ctx = ctx.clone();
            let font = s.v.settings.terminal.font.clone();
            self.env = Some(Env { store: Arc::new(Mutex::new(s)), asks: Default::default(), wake: Arc::new({ let c = ctx.clone(); move || c.request_repaint() }), logs: self.file.with_file_name("ssh-logs"), interactive: true });
            self.font(&ctx, &font);
            if std::mem::take(&mut self.auto) {
                let env = Env { interactive: false, ..self.env().clone() };
                for t in env.vault().tunnels.into_iter().filter(|t| t.auto_start) {
                    self.tunnels.insert(t.id.clone(), start_tunnel(&env, t));
                }
            }
            return true;
        }
        if !self.load.running() {
            self.load(ctx);
        }
        false
    }
    fn env(&self) -> &Env {
        self.env.as_ref().expect("checked by ready")
    }
    /// Changes the vault and shows what went wrong. True when saved.
    fn change(&mut self, f: impl FnOnce(&mut Vault) -> Result<(), Say>) -> bool {
        let r = lock(&self.env().store).change(f);
        let ok = r.is_ok();
        self.msg = r.err().map(Err);
        ok
    }
    fn ask(&mut self, ask: String, text: &str, action: &str, yes: impl FnOnce(&mut Ssh) + 'static) {
        self.question = Some(Question { ask, text: text.into(), action: action.into(), yes: Box::new(yes) });
    }
    /// Installs a Windows font for the terminal, once.
    fn font(&mut self, ctx: &egui::Context, name: &str) {
        let Some((n, f)) = FONTS.iter().find(|f| f.0 == name) else { return };
        if self.fonts.iter().any(|x| x == n) {
            return;
        }
        if let Some(b) = font_file(f).and_then(|p| std::fs::read(p).ok()) {
            use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
            let family = |family, priority| InsertFontFamily { family, priority };
            ctx.add_font(FontInsert::new(n, egui::FontData::from_owned(b), vec![family(egui::FontFamily::Name((*n).into()), FontPriority::Highest)]));
            self.fonts.push(n.to_string());
        }
    }

    fn term_tab(&mut self, p: Session) {
        self.tabs.push(Tab::Term(Term { panes: vec![Pane { s: p, v: View::default(), id: next_id() }], focus: 0, stacked: false, all: false, line: String::new(), past: vec![], at: None, snippets: false }));
        self.active = self.tabs.len();
    }
    fn sessions(&self) -> usize {
        self.tabs.iter().map(|t| if let Tab::Term(t) = t { t.panes.len() } else { 0 }).sum()
    }
    fn connect(&mut self, h: Host, beside: Option<bool>) {
        if self.sessions() >= 48 {
            self.msg = Some(Err(say!("São 48 sessões abertas, o limite. Feche alguma.", "48 sessions are open, the limit. Close one.")));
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
            _ => {
                self.tabs.remove(i);
                self.active = self.active.min(self.tabs.len());
                return;
            }
        };
        self.ask(ask, text, t.t("ssh.close"), move |me| {
            me.tabs.remove(i);
            me.active = me.active.min(me.tabs.len());
        });
    }

    // Questions from connections

    fn prompts(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some((id, kind)) = lock(&self.env().asks).first().map(|a| (a.id, a.kind.clone())) else { return };
        if self.asked != id {
            self.asked = id;
            self.answer.clear();
        }
        let r: Option<Option<Vec<String>>> = match kind {
            AskKind::HostKey { host, kind, fingerprint, old } => {
                let changed = old.is_some();
                let m = ui::modal(ctx, egui::Id::unique("ssh-hostkey")).show(ctx, |ui| {
                    ui.set_width(500.0);
                    ui.horizontal(|ui| {
                        ui::icon(ui, if changed { "ShieldAlert" } else { "Fingerprint" }, 20.0, if changed { P.bad } else { P.corona });
                        ui::section(ui, t.t(if changed { "ssh.hk.mismatchTitle" } else { "ssh.hk.unknownTitle" }));
                    });
                    ui.label(t.t(if changed { "ssh.hk.mismatchText" } else { "ssh.hk.unknownText" }).replace("{h}", &host));
                    let mut rows = vec![(t.tx("Tipo", "Type").into(), kind)];
                    if let Some(o) = old {
                        rows.push((t.tx("Confiada antes", "Trusted before").into(), o));
                    }
                    rows.push((t.tx("Apresentada agora", "Shown now").into(), fingerprint));
                    ui::facts(ui, "hostkey", &rows);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let yes = if changed { ui::danger(ui, t.t("ssh.hk.replace"), true) } else { ui::primary(ui, t.t("ssh.hk.trust"), true) };
                        (yes.clicked(), ui::button(ui, t.t("ssh.hk.reject"), true).clicked())
                    })
                    .inner
                });
                if m.inner.0 { Some(Some(vec![])) } else { (m.inner.1 || m.should_close()).then_some(None) }
            }
            AskKind::Password { host, wrong } => {
                self.answer.resize(1, String::new());
                let help = if wrong { format!("{}\n{}", t.tx("O servidor recusou essa senha. Tente de novo.", "The server refused that password. Try again."), t.t("ssh.pw.help")) } else { t.t("ssh.pw.help").into() };
                password(ctx, t, &t.t("ssh.pw.title").replace("{h}", &host), &help, &mut self.answer[0]).map(|ok| ok.then(|| std::mem::take(&mut self.answer)))
            }
            AskKind::Form { host, text, fields } => {
                self.answer.resize(fields.len(), String::new());
                let m = ui::modal(ctx, egui::Id::unique("ssh-2fa")).show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui::section(ui, t.t("ssh.auth.title"));
                    ui.label(RichText::new(host).color(P.muted));
                    if !text.is_empty() {
                        ui.label(text);
                    }
                    let mut enter = false;
                    for (i, (q, echo)) in fields.iter().enumerate() {
                        let l = ui.label(q);
                        let e = ui.add(TextEdit::singleline(&mut self.answer[i]).password(!echo).desired_width(f32::INFINITY)).labelled_by(l.id);
                        enter |= i + 1 == fields.len() && e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if i == 0 && ui.memory(|m| m.focused().is_none()) && !enter {
                            e.request_focus();
                        }
                    }
                    ui.horizontal(|ui| (ui::primary(ui, t.t("ssh.auth.send"), true).clicked() || enter, ui::button(ui, t.t("ssh.cancel"), true).clicked())).inner
                });
                if m.inner.0 { Some(Some(std::mem::take(&mut self.answer))) } else { (m.inner.1 || m.should_close()).then_some(None) }
            }
        };
        if let Some(r) = r {
            let mut asks = lock(&self.env().asks);
            if let Some(i) = asks.iter().position(|a| a.id == id) {
                let _ = asks.remove(i).reply.send(r); // the connection may have given up meanwhile
            }
        }
    }

    // Vault

    fn vault(&mut self, ui: &mut Ui, t: &I18n) {
        let v = self.env().vault();
        ui::tabs(ui, &mut self.part, &[(Part::Hosts, t.t("ssh.nav.hosts")), (Part::Keys, t.t("ssh.nav.keychain")), (Part::Snippets, t.t("ssh.nav.snippets")), (Part::Tunnels, t.t("ssh.nav.tunnels")), (Part::Known, t.t("ssh.nav.knownHosts"))]);
        match self.part {
            Part::Hosts => self.hosts(ui, t, &v),
            Part::Keys => self.keys(ui, t, &v),
            Part::Snippets => self.snippets(ui, t, &v),
            Part::Tunnels => self.tunnel_list(ui, t, &v),
            Part::Known => self.known(ui, t, &v),
        }
    }

    fn new_host(&self, v: &Vault) -> Host {
        Host { theme_id: v.settings.terminal.default_theme_id.clone(), log_session: v.settings.terminal.log_by_default, ..Default::default() }
    }

    fn hosts(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        let ctx = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            if ui::primary(ui, t.t("ssh.host.new"), true).clicked() {
                self.form = Some(Form::Host(self.new_host(v), String::new()));
            }
            if ui::button(ui, t.t("ssh.quick.button"), true).on_hover_text("Ctrl+Shift+T").clicked() {
                self.form = Some(Form::Quick(String::new(), None));
            }
            if ui::button(ui, t.t("ssh.serial.button"), !self.ports.running()).on_hover_text(t.t("ssh.serial.help")).clicked() {
                self.ports.start(&ctx, Serial::ports);
            }
            ui.menu_button(t.tx("Mais", "More"), |ui| {
                if ui.button(t.t("ssh.group.new")).clicked() {
                    self.form = Some(Form::Name(false, String::new()));
                }
                if ui.button(t.t("ssh.import.button")).clicked() {
                    self.config.start(&ctx, || {
                        let f = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(r".ssh\config");
                        let s = std::fs::read_to_string(&f).map_err(|e| say!("Não foi possível ler {}: {}", "Could not read {}: {}", f.display(), e))?;
                        Ok(parse_config(&s))
                    });
                }
                if ui.button(t.t("ssh.set.title")).clicked() {
                    self.form = Some(Form::Settings(v.settings.terminal.clone()));
                }
            });
            crate::hinted(ui, TextEdit::singleline(&mut self.search).desired_width(240.0), t.t("ssh.host.search"));
        });
        if v.hosts.is_empty() {
            ui::card(ui, |ui| ui.label(RichText::new(t.t("ssh.host.empty")).color(P.muted)));
            return;
        }
        let q = self.search.trim().to_lowercase();
        let hit = |h: &&Host| q.is_empty() || h.label.to_lowercase().contains(&q) || h.hostname.to_lowercase().contains(&q) || h.tags.iter().any(|t| t.to_lowercase().contains(&q));
        let mut any = false;
        let groups = v.groups.iter().map(|g| (g.id.as_str(), g.name.as_str())).chain([("", if v.groups.is_empty() { "" } else { t.t("ssh.host.noGroup") })]);
        for (gid, name) in groups {
            let list: Vec<&Host> = v.hosts.iter().filter(|h| if gid.is_empty() { !v.groups.iter().any(|g| g.id == h.group_id) } else { h.group_id == gid }).filter(hit).collect();
            if list.is_empty() && (gid.is_empty() || !q.is_empty()) {
                continue;
            }
            any |= !list.is_empty();
            if !name.is_empty() {
                ui.horizontal(|ui| {
                    ui::section(ui, name);
                    ui.label(RichText::new(list.len().to_string()).color(P.muted));
                    if !gid.is_empty() && dh_core::ui::icon_button(ui, "X", &t.t("ssh.group.deleteNamed").replace("{n}", name)).clicked() {
                        let id = gid.to_string();
                        self.ask(t.t("ssh.group.confirmDelete").replace("{n}", name), "", t.t("ssh.delete"), move |me| _ = me.change(|v| { v.drop_group(&id); Ok(()) }));
                    }
                });
            }
            for h in list {
                self.host_row(ui, t, v, h);
            }
        }
        if !any {
            ui::help(ui, t.t("ssh.host.noMatch"));
        }
    }

    fn host_row(&mut self, ui: &mut Ui, t: &I18n, v: &Vault, h: &Host) {
        // sensed before what is inside, so that the buttons keep their clicks
        let row = ui.scope_builder(egui::UiBuilder::new().id_salt(&h.id).sense(egui::Sense::click()), |ui| {
            egui::Frame::new().fill(P.card).stroke(egui::Stroke::new(1.0, P.line)).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui::icon(ui, "Server", 18.0, P.muted);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(&h.label).font(theme::semibold(13.5)).color(P.strong));
                    let mut s = format!("{}@{}:{}", h.username, h.hostname, h.port);
                    if let Some(j) = v.host(&h.jump_host_id) {
                        s += &format!("  {} {}", t.t("ssh.host.via"), j.label);
                    }
                    if !h.tags.is_empty() {
                        s += &format!("  [{}]", h.tags.join(", "));
                    }
                    ui.label(RichText::new(s).font(theme::mono(11.5)).color(P.muted));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui::button(ui, t.t("ssh.delete"), true).clicked() {
                        let id = h.id.clone();
                        let through: Vec<&str> = v.hosts.iter().filter(|x| x.jump_host_id == h.id).map(|x| x.label.as_str()).collect();
                        let text = if through.is_empty() { String::new() } else { t.tx("Estes servidores passam por ele e vão passar a conectar direto: {l}.", "These servers go through it and will connect directly from now on: {l}.").replace("{l}", &through.join(", ")) };
                        self.ask(t.t("ssh.host.confirmDelete").replace("{n}", &h.label), &text, t.t("ssh.delete"), move |me| {
                            me.env().vault().tunnels.iter().filter(|t| t.host_id == id).for_each(|t| _ = me.tunnels.remove(&t.id));
                            me.change(|v| { v.drop_host(&id); Ok(()) });
                        });
                    }
                    if ui::button(ui, t.t("ssh.edit"), true).clicked() {
                        self.form = Some(Form::Host(h.clone(), h.tags.join(", ")));
                    }
                    if ui::button(ui, t.t("ssh.connect"), true).clicked() {
                        self.connect(h.clone(), None);
                    }
                });
            });
            });
        });
        if row.response.double_clicked() {
            self.connect(h.clone(), None);
        }
    }

    fn keys(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        ui.horizontal(|ui| {
            if ui::primary(ui, t.t("ssh.key.new"), true).clicked() {
                self.form = Some(Form::Key(Credential::default(), String::new(), String::new()));
            }
            if ui::button(ui, t.t("ssh.key.generate"), !self.newkey.running()).clicked() {
                self.form = Some(Form::NewKey { label: String::new(), rsa: false, pass: String::new() });
            }
            if self.newkey.running() {
                dh_core::ui::spinner(ui);
            }
        });
        ui::help(ui, t.tx("Senhas e chaves ficam criptografadas pelo Windows para este usuário.", "Passwords and keys are encrypted by Windows for this user."));
        if v.credentials.is_empty() {
            ui::card(ui, |ui| ui.label(RichText::new(t.t("ssh.key.empty")).color(P.muted)));
        }
        for c in &v.credentials {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui::icon(ui, if c.kind == "password" { "Lock" } else { "KeyRound" }, 18.0, P.muted);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&c.label).font(theme::semibold(13.5)).color(P.strong));
                        let kind = t.t(match c.kind.as_str() { "ssh_key" => "ssh.key.kind.key", "agent" => "ssh.key.kind.agent", _ => "ssh.key.kind.password" });
                        let mut s = format!("{kind} {} {}", c.algorithm, c.username);
                        if !c.passphrase.is_empty() {
                            s += &format!(" ({})", t.t("ssh.key.hasPassphrase"));
                        }
                        ui.label(RichText::new(s).color(P.muted));
                        if !c.fingerprint_sha256.is_empty() {
                            ui.label(RichText::new(&c.fingerprint_sha256).font(theme::mono(11.0)).color(P.muted));
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui::button(ui, t.t("ssh.delete"), true).clicked() {
                            let (id, n) = (c.id.clone(), v.hosts.iter().filter(|h| h.credential_id == c.id).count());
                            self.ask(t.t("ssh.key.confirmDelete").replace("{n}", &c.label).replace("{u}", &n.to_string()), "", t.t("ssh.delete"), move |me| _ = me.change(|v| { v.drop_credential(&id); Ok(()) }));
                        }
                        if ui::button(ui, t.t("ssh.edit"), true).clicked() {
                            self.form = Some(Form::Key(c.clone(), String::new(), String::new()));
                        }
                        if !c.public_key.is_empty() && ui::button(ui, t.t("ssh.key.copyPublic"), true).clicked() {
                            ui.ctx().copy_text(c.public_key.clone());
                        }
                    });
                });
            });
        }
    }

    fn snippets(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        ui.horizontal(|ui| {
            if ui::primary(ui, t.t("ssh.snip.new"), true).clicked() {
                self.form = Some(Form::Snippet(Snippet::default()));
            }
            if ui::button(ui, t.t("ssh.snip.newPackage"), true).clicked() {
                self.form = Some(Form::Name(true, String::new()));
            }
            crate::hinted(ui, TextEdit::singleline(&mut self.search).desired_width(220.0), t.t("ssh.snip.search"));
        });
        if v.snippets.is_empty() {
            ui::card(ui, |ui| ui.label(RichText::new(t.t("ssh.snip.empty")).color(P.muted)));
        }
        let q = self.search.trim().to_lowercase();
        for (pid, name) in v.snippet_packages.iter().map(|p| (p.id.as_str(), p.name.as_str())).chain([("", t.t("ssh.snip.noPackage"))]) {
            let list: Vec<_> = v.snippets.iter().filter(|s| if pid.is_empty() { !v.snippet_packages.iter().any(|p| p.id == s.package_id) } else { s.package_id == pid }).filter(|s| q.is_empty() || s.name.to_lowercase().contains(&q) || s.body.to_lowercase().contains(&q)).collect();
            if list.is_empty() && pid.is_empty() {
                continue;
            }
            if !v.snippet_packages.is_empty() {
                ui.horizontal(|ui| {
                    ui::section(ui, name);
                    if !pid.is_empty() && dh_core::ui::icon_button(ui, "X", &t.t("ssh.delete")).clicked() {
                        let id = pid.to_string();
                        self.ask(t.t("ssh.snip.confirmDelete").replace("{n}", name), t.tx("Os comandos continuam salvos, sem pacote.", "The commands stay saved, without a package."), t.t("ssh.delete"), move |me| _ = me.change(|v| { v.snippet_packages.retain(|p| p.id != id); Ok(()) }));
                    }
                });
                if list.is_empty() {
                    ui::help(ui, t.t("ssh.snip.emptyPackage"));
                }
            }
            for s in list {
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&s.name).font(theme::semibold(13.5)).color(P.strong));
                        if s.run_on_connect {
                            ui.label(RichText::new(t.t("ssh.snip.onConnectTag")).color(P.warn));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui::button(ui, t.t("ssh.delete"), true).clicked() {
                                let id = s.id.clone();
                                self.ask(t.t("ssh.snip.confirmDelete").replace("{n}", &s.name), "", t.t("ssh.delete"), move |me| _ = me.change(|v| { v.drop_snippet(&id); Ok(()) }));
                            }
                            if ui::button(ui, t.t("ssh.edit"), true).clicked() {
                                self.form = Some(Form::Snippet(s.clone()));
                            }
                            if ui::button(ui, t.t("ssh.snip.run"), self.sessions() > 0).on_disabled_hover_text(t.t("ssh.snip.noLive")).clicked() {
                                self.run_form(s, vec![]);
                            }
                        });
                    });
                    ui.add(egui::Label::new(RichText::new(s.body.lines().take(3).collect::<Vec<_>>().join("\n")).font(theme::mono(11.5)).color(P.soft)).truncate());
                });
            }
        }
    }
    fn run_form(&mut self, s: &Snippet, targets: Vec<u64>) {
        let values = s.args_schema.iter().map(|a| (a.name.clone(), a.default.clone())).collect();
        self.form = Some(Form::Run(s.clone(), values, targets));
    }

    fn tunnel_list(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        if ui::primary(ui, t.t("ssh.tun.new"), !v.hosts.is_empty()).on_disabled_hover_text(t.t("ssh.tun.needHost")).clicked() {
            self.form = Some(Form::Tunnel(Tunnel { host_id: v.hosts[0].id.clone(), ..Default::default() }));
        }
        if v.tunnels.is_empty() {
            ui::card(ui, |ui| ui.label(RichText::new(t.t(if v.hosts.is_empty() { "ssh.tun.needHost" } else { "ssh.tun.empty" })).color(P.muted)));
        }
        for x in &v.tunnels {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let run = self.tunnels.get(&x.id);
                    let st = run.map(|r| lock(&r.status).clone());
                    let on = matches!(st, Some(TunStatus::Active | TunStatus::Starting));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(if x.label.is_empty() { t.t("ssh.tun.host") } else { &x.label }).font(theme::semibold(13.5)).color(P.strong));
                        let to = if x.kind == "dynamic" { "SOCKS5".into() } else { format!("{}:{}", x.target_host, x.target_port) };
                        let h = v.host(&x.host_id).map_or("--", |h| &h.label);
                        ui.label(RichText::new(match x.kind.as_str() {
                            "remote" => format!("-R  {h} {}:{} > {to}", x.bind_address, x.bind_port),
                            "dynamic" => format!("-D  {}:{} > {h}", x.bind_address, x.bind_port),
                            _ => format!("-L  {}:{} > {h} > {to}", x.bind_address, x.bind_port),
                        }).font(theme::mono(11.5)).color(P.muted));
                        match (&st, run) {
                            (Some(TunStatus::Starting), _) => _ = ui.label(RichText::new(t.t("ssh.tun.starting")).color(P.warn)),
                            (Some(TunStatus::Failed(e)), _) => _ = ui.label(RichText::new(e.of(t)).color(P.bad)),
                            (Some(TunStatus::Active), Some(r)) => _ = ui.label(RichText::new(format!("{}   {} {}   ↑ {}  ↓ {}", t.t("ssh.tun.active"), r.flow.open.load(Relaxed), t.t("ssh.tun.conns"), t.bytes(r.flow.up.load(Relaxed) as f64), t.bytes(r.flow.down.load(Relaxed) as f64))).color(P.ok)),
                            _ => {}
                        }
                        if let Some(e) = run.filter(|_| on).and_then(|r| lock(&r.flow.last).clone()) {
                            ui.label(RichText::new(e.of(t)).color(P.warn));
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui::button(ui, t.t("ssh.delete"), true).clicked() {
                            let id = x.id.clone();
                            self.ask(t.t("ssh.tun.confirmDelete").replace("{n}", &x.label), "", t.t("ssh.delete"), move |me| {
                                me.tunnels.remove(&id);
                                me.change(|v| { v.tunnels.retain(|t| t.id != id); Ok(()) });
                            });
                        }
                        if ui::button(ui, t.t("ssh.edit"), !on).clicked() {
                            self.form = Some(Form::Tunnel(x.clone()));
                        }
                        if on {
                            if ui::button(ui, t.tx("Desligar", "Turn off"), true).clicked() {
                                self.tunnels.remove(&x.id);
                            }
                        } else if ui::button(ui, t.tx("Ligar", "Turn on"), true).clicked() {
                            let r = start_tunnel(self.env(), x.clone());
                            self.tunnels.insert(x.id.clone(), r);
                        }
                    });
                });
            });
        }
    }

    fn known(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        ui::section(ui, t.t("ssh.kh.title"));
        ui::help(ui, t.t(if v.known_hosts.is_empty() { "ssh.kh.empty" } else { "ssh.kh.help" }));
        let day = |s: &str| chrono::DateTime::parse_from_rfc3339(s).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format("%d/%m/%Y %H:%M").to_string());
        for k in &v.known_hosts {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("{}:{}  {}", k.hostname, k.port, k.key_type)).color(P.strong));
                        ui.label(RichText::new(&k.fingerprint_sha256).font(theme::mono(11.5)).color(P.muted));
                        ui.label(RichText::new(format!("{} {}, {} {}", t.t("ssh.kh.trusted"), day(&k.trusted_at), t.t("ssh.kh.seen"), day(&k.last_seen_at))).size(12.0).color(P.muted));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui::button(ui, t.t("ssh.kh.revoke"), true).clicked() {
                            let (h, p) = (k.hostname.clone(), k.port);
                            self.ask(t.t("ssh.kh.confirmRevoke").replace("{h}", &h), "", t.t("ssh.kh.revoke"), move |me| _ = me.change(|v| { v.known_hosts.retain(|k| !(k.hostname == h && k.port == p)); Ok(()) }));
                        }
                    });
                });
            });
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.t("ssh.logs.title"));
            if ui::button(ui, t.t("ssh.logs.folder"), true).clicked() && !sys::open_path(&self.env().logs) {
                self.msg = Some(Err(say!("Nenhum log foi gravado ainda.", "No log has been written yet.")));
            }
        });
        if v.session_logs.is_empty() {
            ui::help(ui, t.t("ssh.logs.empty"));
        }
        for l in v.session_logs.iter().take(100) {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}  {}", day(&l.started_at), l.host)).font(theme::mono(11.5)).color(P.soft));
                if !l.error.is_empty() {
                    ui.label(RichText::new(&l.error).size(12.0).color(P.warn));
                }
                if !l.log_file_path.is_empty() && dh_core::ui::small(ui, t.t("ssh.logs.open")).clicked() {
                    sys::open_path(std::path::Path::new(&l.log_file_path));
                }
            });
        }
    }

    // Terminals

    /// Sends typed bytes to the pane, or to all of them when broadcasting.
    fn type_in(x: &Term, pane: usize, b: &[u8]) {
        if b.is_empty() {
            return;
        }
        x.panes.iter().enumerate().filter(|(i, _)| x.all || *i == pane).for_each(|(_, p)| p.s.send(b));
    }
    fn paste_in(x: &mut Term, pane: usize, text: &str) {
        let all = x.all;
        for (i, p) in x.panes.iter_mut().enumerate() {
            if all || i == pane {
                let b = lock(&p.s.s).p.screen().bracketed_paste();
                p.s.send(term::paste_bytes(text, b));
                p.v.back = 0;
            }
        }
    }

    fn terminal(&mut self, ui: &mut Ui, t: &I18n, i: usize) {
        let ctx = ui.ctx().clone();
        let v = self.env().vault();
        let set = v.settings.terminal.clone();
        let Tab::Term(x) = &mut self.tabs[i] else { return };
        x.focus = x.focus.min(x.panes.len() - 1);
        let mut form = None;
        let (mut again, mut gone, mut files) = (None, None, None);
        let mut set_new = None;
        ui.horizontal_wrapped(|ui| {
            let p = &x.panes[x.focus];
            let status = p.s.status();
            let label = lock(&p.s.s).p.callbacks().title.clone();
            let (c, s) = match &status {
                Status::Connecting => (P.warn, t.t("ssh.term.connecting").to_string()),
                Status::Open => (P.ok, if label.is_empty() { p.s.title.clone() } else { label }),
                Status::Closed(None) => (P.muted, t.t("ssh.term.closed").into()),
                Status::Closed(Some(e)) => (P.bad, e.of(t).into()),
            };
            ui.label(RichText::new("●").color(c));
            ui.label(RichText::new(s).color(P.soft));
            if matches!(status, Status::Closed(_)) && ui::primary(ui, t.t("ssh.term.reconnect"), true).clicked() {
                again = Some(x.focus);
            }
            if x.panes.len() < 4 {
                if ui::button(ui, t.t("ssh.term.splitH"), true).on_hover_text("Ctrl+Shift+D").clicked() {
                    form = Some(Form::Quick(String::new(), Some(false)));
                }
                if ui::button(ui, t.t("ssh.term.splitV"), true).clicked() {
                    form = Some(Form::Quick(String::new(), Some(true)));
                }
            }
            if x.panes.len() > 1 {
                if ui::button(ui, t.t("ssh.term.closePane"), true).clicked() {
                    gone = Some(x.focus);
                }
                dh_core::ui::check(ui, &mut x.all, t.t("ssh.term.broadcast")).on_hover_text(t.t("ssh.term.broadcastHelp"));
            }
            let link = lock(&p.s.link).clone();
            if let Some(l) = link
                && ui::button(ui, "SFTP", true).on_hover_text(t.t("ssh.term.openSftp")).clicked()
            {
                files = Some(l);
            }
            if p.s.serial.is_some() && ui::button(ui, t.t("ssh.serial.break"), status == Status::Open).clicked() {
                p.s.send_break();
            }
            dh_core::ui::check(ui, &mut x.snippets, t.t("ssh.nav.snippets"));
            if dh_core::ui::check(ui, &mut set.command_box.clone(), t.t("ssh.set.commandBox")).clicked() {
                set_new = Some(TermSettings { command_box: !set.command_box, ..set.clone() });
            }
            if let Some(l) = &lock(&p.s.s).log {
                ui.label(RichText::new(t.t("ssh.term.logOn")).size(12.0).color(P.muted)).on_hover_text(l.display().to_string());
            }
        });
        let (split, cast) = ctx.input_mut(|i| (i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::D), i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::B)));
        if split && x.panes.len() < 4 {
            form = Some(Form::Quick(String::new(), Some(false)));
        }
        if cast && x.panes.len() > 1 {
            x.all = !x.all;
        }
        if x.all && x.panes.len() > 1 {
            ui::notice(ui, P.warn, &t.t("ssh.term.broadcastBanner").replace("{n}", &x.panes.len().to_string()));
        }
        if !set.hint_seen {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t.t("ssh.hint.text")).color(P.soft));
                if ui::button(ui, t.t("ssh.hint.use"), true).clicked() {
                    set_new = Some(TermSettings { key_mode: "simple".into(), command_box: true, hint_seen: true, ..set.clone() });
                }
                if ui::button(ui, t.t("ssh.hint.keep"), true).clicked() {
                    set_new = Some(TermSettings { hint_seen: true, ..set.clone() });
                }
            });
        }
        if x.snippets {
            let mut run = None;
            ui.horizontal_wrapped(|ui| {
                if v.snippets.is_empty() {
                    ui::help(ui, t.t("ssh.snip.none"));
                }
                for s in &v.snippets {
                    if ui.button(&s.name).on_hover_text(&s.body).clicked() {
                        run = Some(s.clone());
                    }
                }
            });
            if let Some(s) = run {
                let to: Vec<u64> = x.panes.iter().enumerate().filter(|(i, _)| x.all || *i == x.focus).map(|(_, p)| p.id).collect();
                let values = s.args_schema.iter().map(|a| (a.name.clone(), a.default.clone())).collect();
                form = Some(Form::Run(s, values, to));
            }
        }

        // the page scrolls, so the terminal takes what is visible
        let box_h = if set.command_box { 74.0 } else { 0.0 };
        let space = vec2(ui.available_width(), (ui.clip_rect().bottom() - ui.cursor().top() - 26.0 - box_h).max(260.0));
        let n = x.panes.len() as f32;
        let gap = 8.0;
        let size = if x.stacked { vec2(space.x, (space.y - gap * (n - 1.0)) / n) } else { vec2((space.x - gap * (n - 1.0)) / n, space.y) };
        let origin = ui.cursor().min;
        ui.allocate_space(space);
        let asked = ctx.memory(|m| m.top_modal_layer().is_some());
        let free = !ctx.any_popup_open() && !asked;
        for k in 0..x.panes.len() {
            let step = if x.stacked { vec2(0.0, (size.y + gap) * k as f32) } else { vec2((size.x + gap) * k as f32, 0.0) };
            let rect = egui::Rect::from_min_size(origin + step, size);
            let p = &mut x.panes[k];
            let id = egui::Id::unique(("ssh-pane", p.id));
            let (r, did) = ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| term::show(ui, t, &p.s, &mut p.v, &set, size, id, set.bell)).inner;
            if r.has_focus() && x.focus != k {
                x.focus = k;
            }
            // a question on top gets the keyboard: what is typed in it is not for the terminal
            if asked && r.has_focus() {
                r.surrender_focus();
            }
            if free && !set.command_box && x.focus == k && ctx.memory(|m| m.focused().is_none()) {
                r.request_focus();
            }
            if did.bell {
                unsafe { _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(Default::default()) };
            }
            if let Some(c) = did.copy.filter(|c| !c.is_empty()) {
                ctx.copy_text(c);
            }
            if let Some(text) = did.paste {
                let all = x.all;
                // in a broadcast each pane may treat the paste differently
                let runs = x.panes.iter().enumerate().any(|(i, p)| (all || i == k) && term::runs(&text, lock(&p.s.s).p.screen().bracketed_paste()));
                if set.confirm_paste && runs {
                    form = Some(Form::Paste(x.panes[k].id, text));
                } else {
                    Self::paste_in(x, k, &text);
                }
            }
            if set.key_mode == "simple" {
                r.context_menu(|ui| {
                    let ask = |ui: &mut Ui, k: &str| ui.button(t.t(k)).clicked();
                    if ask(ui, "ssh.menu.copy") {
                        ctx.memory_mut(|m| m.request_focus(id));
                        ctx.input_mut(|i| i.events.push(egui::Event::Copy));
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestCopy);
                    }
                    if ask(ui, "ssh.menu.paste") {
                        ctx.memory_mut(|m| m.request_focus(id));
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    }
                    if ask(ui, "ssh.menu.find") {
                        x.panes[k].v.find.get_or_insert_default();
                    }
                    if ask(ui, "ssh.menu.interrupt") {
                        x.panes[k].s.send([3]);
                    }
                    if ask(ui, "ssh.menu.clear") {
                        let mut s = lock(&x.panes[k].s.s);
                        s.p.screen_mut().clear_scrollback();
                        drop(s);
                        x.panes[k].s.send([0x0c]);
                    }
                });
            }
            Self::type_in(x, k, &did.input);
        }

        if set.command_box {
            ui.horizontal(|ui| {
                let id = egui::Id::unique(("ssh-box", i));
                let focused = ctx.memory(|m| m.has_focus(id));
                // taken before the text box sees them
                let (mut send, mut tab, mut step) = (false, false, 0);
                if focused {
                    ctx.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false }));
                    let one = !x.line.contains('\n');
                    ctx.input_mut(|i| {
                        send = i.consume_key(Modifiers::NONE, Key::Enter);
                        tab = i.consume_key(Modifiers::NONE, Key::Tab);
                        if one {
                            step = i32::from(i.consume_key(Modifiers::NONE, Key::ArrowUp)) - i32::from(i.consume_key(Modifiers::NONE, Key::ArrowDown));
                        }
                    });
                }
                let e = crate::hinted(ui, TextEdit::multiline(&mut x.line).id(id).font(theme::mono(13.0)).desired_rows(2).desired_width(ui.available_width() - 90.0), t.t("ssh.box.placeholder"));
                send |= ui::primary(ui, t.t("ssh.auth.send"), true).on_hover_text(t.t("ssh.box.sendHint")).clicked();
                if e.changed() {
                    x.at = None;
                }
                if e.has_focus() && x.line.is_empty() && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
                    Self::type_in(x, x.focus, &[3]);
                }
                if step != 0 && !x.past.is_empty() {
                    let last = x.past.len() as i32 - 1;
                    let at = x.at.map_or(if step > 0 { last } else { last + 1 }, |a| a as i32 - step);
                    x.at = (0..=last).contains(&at.max(0)).then_some(at.max(0) as usize);
                    x.line = x.at.map(|a| x.past[a].clone()).unwrap_or_default();
                }
                if send {
                    let line = std::mem::take(&mut x.line);
                    if !line.trim().is_empty() && x.past.last() != Some(&line) {
                        x.past.push(line.clone());
                        if x.past.len() > 200 {
                            x.past.remove(0);
                        }
                    }
                    x.at = None;
                    Self::type_in(x, x.focus, (line.replace('\n', "\r") + "\r").as_bytes());
                    e.request_focus();
                } else if tab {
                    let line = std::mem::take(&mut x.line);
                    Self::type_in(x, x.focus, (line + "\t").as_bytes());
                }
            });
        }

        // after the borrow of the tab
        if let Some(k) = again {
            let old = &x.panes[k].s;
            let env = self.env.as_ref().expect("checked by ready");
            let new = match (&old.host, &old.serial) {
                // what was changed in the vault since then counts
                (Some(h), _) => Session::ssh(env, v.host(&h.id).cloned().unwrap_or(h.clone())),
                (_, Some(c)) => Session::serial(env, c.clone()),
                _ => unreachable!("a session is one of the two"),
            };
            x.panes[k].s = new;
        }
        if let Some(k) = gone {
            let (id, live) = (x.panes[k].id, x.panes[k].s.live());
            if live && set.confirm_close {
                self.ask(t.tx("Encerrar a sessão deste painel?", "End the session in this pane?").into(), "", t.t("ssh.term.closePane"), move |me| me.close_pane(id));
            } else {
                self.close_pane(id);
            }
        }
        if let Some(l) = files {
            self.tabs.push(Tab::Files(Box::new(Files::new(l, &ctx))));
            self.active = self.tabs.len();
        }
        if let Some(n) = set_new {
            self.change(|v| {
                v.settings.terminal = n;
                Ok(())
            });
        }
        if form.is_some() {
            self.form = form;
        }
    }

    fn pane(&mut self, id: u64) -> Option<(&mut Term, usize)> {
        self.tabs.iter_mut().find_map(|t| match t {
            Tab::Term(x) => x.panes.iter().position(|p| p.id == id).map(|k| (x, k)),
            _ => None,
        })
    }

    fn close_pane(&mut self, id: u64) {
        if let Some((x, k)) = self.pane(id).filter(|(x, _)| x.panes.len() > 1) {
            x.panes.remove(k);
            x.focus = 0;
            x.all &= x.panes.len() > 1;
        }
    }

    // Forms

    fn forms(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(form) = self.form.take() else { return };
        let v = self.env().vault();
        let (mut ok, mut no) = (false, false);
        let mut form = form;
        let mut extra: Option<Box<dyn FnOnce(&mut Ssh)>> = None;
        let m = ui::modal(ctx, egui::Id::unique("ssh-form")).show(ctx, |ui| {
            ui.set_width(520.0);
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() - 160.0).auto_shrink([false, true]).show(ui, |ui| {
                let field = |ui: &mut Ui, label: &str, s: &mut String| {
                    let l = ui.label(RichText::new(label).color(P.muted));
                    ui.add(TextEdit::singleline(s).desired_width(f32::INFINITY)).labelled_by(l.id)
                };
                let pick = |ui: &mut Ui, label: &str, value: &mut String, list: &mut dyn Iterator<Item = (String, String)>| {
                    let l = ui.label(RichText::new(label).color(P.muted));
                    let list: Vec<_> = list.collect();
                    let now = list.iter().find(|x| x.0 == *value).map_or("--", |x| &x.1);
                    dh_core::ui::combo(label).selected_text(now).width(ui.available_width()).show_ui(ui, |ui| {
                        for (id, n) in &list {
                            dh_core::ui::choice(ui, value, id.clone(), n);
                        }
                    }).response.labelled_by(l.id);
                };
                let port = |ui: &mut Ui, label: &str, p: &mut u16| {
                    let l = ui.label(RichText::new(label).color(P.muted));
                    ui.add(egui::DragValue::new(p).range(0..=65535)).labelled_by(l.id);
                };
                match &mut form {
                    Form::Host(h, tags) => {
                        ui::section(ui, t.t(if v.host(&h.id).is_some() { "ssh.host.edit" } else { "ssh.host.new" }));
                        field(ui, t.t("ssh.host.label"), &mut h.label);
                        field(ui, t.t("ssh.host.address"), &mut h.hostname);
                        port(ui, t.t("ssh.host.port"), &mut h.port);
                        field(ui, t.t("ssh.host.username"), &mut h.username);
                        pick(ui, t.t("ssh.host.credential"), &mut h.credential_id, &mut [(String::new(), t.t("ssh.host.askPassword").to_string())].into_iter().chain(v.credentials.iter().map(|c| (c.id.clone(), c.label.clone()))));
                        ui::help(ui, t.t("ssh.host.credentialHelp"));
                        dh_core::ui::fold(t.tx("Mais opções", "More options")).show(ui, |ui| {
                            pick(ui, t.t("ssh.host.group"), &mut h.group_id, &mut [(String::new(), t.t("ssh.host.noGroup").to_string())].into_iter().chain(v.groups.iter().map(|c| (c.id.clone(), c.name.clone()))));
                            pick(ui, t.t("ssh.host.jump"), &mut h.jump_host_id, &mut [(String::new(), t.t("ssh.host.direct").to_string())].into_iter().chain(v.hosts.iter().filter(|x| x.id != h.id).map(|c| (c.id.clone(), c.label.clone()))));
                            ui::help(ui, t.t("ssh.host.jumpHelp"));
                            pick(ui, t.t("ssh.host.startup"), &mut h.startup_snippet_id, &mut [(String::new(), t.t("ssh.none").to_string())].into_iter().chain(v.snippets.iter().map(|c| (c.id.clone(), c.name.clone()))));
                            pick(ui, t.t("ssh.host.theme"), &mut h.theme_id, &mut term::THEMES.iter().map(|x| (x.id.to_string(), x.name.to_string())));
                            field(ui, t.t("ssh.host.charset"), &mut h.charset);
                            let mut s = h.keepalive_interval_ms / 1000;
                            ui.label(RichText::new(t.t("ssh.host.keepalive")).color(P.muted));
                            ui.add(egui::DragValue::new(&mut s).range(0..=300));
                            h.keepalive_interval_ms = s * 1000;
                            field(ui, t.t("ssh.host.tags"), tags);
                            dh_core::ui::check(ui, &mut h.log_session, t.t("ssh.host.log")).on_hover_text(t.t("ssh.host.logHelp"));
                            dh_core::ui::check(ui, &mut h.agent_forward, t.t("ssh.host.agentForward"));
                            ui::help(ui, t.t("ssh.host.agentForwardHelp"));
                        });
                    }
                    Form::Key(c, secret, pass) => {
                        let old = v.credential(&c.id).is_some();
                        ui::section(ui, t.t(if old { "ssh.key.edit" } else { "ssh.key.new" }));
                        field(ui, t.t("ssh.key.label"), &mut c.label);
                        field(ui, t.t("ssh.key.username"), &mut c.username);
                        if !old {
                            pick(ui, t.t("ssh.key.kind"), &mut c.kind, &mut [("password", "ssh.key.kind.password"), ("ssh_key", "ssh.key.kind.key"), ("agent", "ssh.key.kind.agent")].into_iter().map(|(a, b)| (a.to_string(), t.t(b).to_string())));
                        }
                        match c.kind.as_str() {
                            "agent" => _ = ui::help(ui, t.t("ssh.key.agentHelp")),
                            "ssh_key" => {
                                let l = ui.label(RichText::new(t.t("ssh.key.private")).color(P.muted));
                                ui.add(TextEdit::multiline(secret).font(theme::mono(11.0)).desired_rows(6).desired_width(f32::INFINITY)).labelled_by(l.id);
                                if ui::button(ui, t.tx("Escolher arquivo...", "Choose a file..."), true).clicked()
                                    && let Some(f) = rfd::FileDialog::new().pick_file()
                                {
                                    match std::fs::metadata(&f).map(|m| m.len()) {
                                        Ok(n) if n < 100_000 => match std::fs::read_to_string(&f) {
                                            Ok(s) => *secret = s,
                                            Err(e) => self.msg = Some(Err(e.into())),
                                        },
                                        _ => self.msg = Some(Err(say!("Esse arquivo não é uma chave privada.", "That file is not a private key."))),
                                    }
                                }
                                let l = ui.label(RichText::new(t.t("ssh.key.passphrase")).color(P.muted));
                                ui.add(TextEdit::singleline(pass).password(true).desired_width(f32::INFINITY)).labelled_by(l.id);
                            }
                            _ => {
                                let l = ui.label(RichText::new(t.t("ssh.key.password")).color(P.muted));
                                ui.add(TextEdit::singleline(secret).password(true).desired_width(f32::INFINITY)).labelled_by(l.id);
                            }
                        }
                        if old && c.kind != "agent" {
                            ui::help(ui, t.t("ssh.key.keepSecret"));
                        }
                    }
                    Form::NewKey { label, rsa, pass } => {
                        ui::section(ui, t.t("ssh.key.generate"));
                        field(ui, t.t("ssh.key.label"), label);
                        ui.horizontal(|ui| {
                            dh_core::ui::radio(ui, rsa, false, "Ed25519");
                            dh_core::ui::radio(ui, rsa, true, "RSA 4096");
                        });
                        ui::help(ui, t.t("ssh.key.algoHelp"));
                        let l = ui.label(RichText::new(t.t("ssh.key.passphraseOpt")).color(P.muted));
                        ui.add(TextEdit::singleline(pass).password(true).desired_width(f32::INFINITY)).labelled_by(l.id);
                    }
                    Form::PublicKey(k) => {
                        ui.label(t.t("ssh.key.generated"));
                        ui.add(egui::Label::new(RichText::new(k.as_str()).font(theme::mono(11.5))).wrap());
                        if ui::button(ui, t.t("ssh.copy"), true).clicked() {
                            ctx.copy_text(k.clone());
                        }
                    }
                    Form::Snippet(s) => {
                        ui::section(ui, t.t(if s.name.is_empty() { "ssh.snip.new" } else { "ssh.snip.edit" }));
                        field(ui, t.t("ssh.snip.name"), &mut s.name);
                        let l = ui.label(RichText::new(t.t("ssh.snip.body")).color(P.muted));
                        ui.add(TextEdit::multiline(&mut s.body).font(theme::mono(12.0)).desired_rows(6).desired_width(f32::INFINITY)).labelled_by(l.id);
                        ui::help(ui, t.t("ssh.snip.bodyHelp"));
                        for n in placeholders(&s.body) {
                            if !s.args_schema.iter().any(|a| a.name == n) {
                                s.args_schema.push(Arg { name: n.clone(), ..Default::default() });
                            }
                            let a = s.args_schema.iter_mut().find(|a| a.name == n).expect("just added");
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&n).font(theme::mono(12.0)));
                                crate::hinted(ui, TextEdit::singleline(&mut a.default), t.t("ssh.snip.default"));
                                dh_core::ui::check(ui, &mut a.raw, t.t("ssh.snip.raw")).on_hover_text(t.t("ssh.snip.rawHelp"));
                            });
                        }
                        if !v.snippet_packages.is_empty() {
                            pick(ui, t.t("ssh.snip.package"), &mut s.package_id, &mut [(String::new(), t.t("ssh.snip.noPackage").to_string())].into_iter().chain(v.snippet_packages.iter().map(|c| (c.id.clone(), c.name.clone()))));
                        }
                        dh_core::ui::check(ui, &mut s.run_on_connect, t.t("ssh.snip.onConnect"));
                        let empty = s.unset();
                        if s.run_on_connect && !empty.is_empty() {
                            ui::notice(ui, P.warn, &t.tx("Ao conectar, este comando não roda enquanto faltar o valor padrão de: {l}.", "On connect, this command does not run while the default value is missing for: {l}.").replace("{l}", &empty.join(", ")));
                        }
                    }
                    Form::Tunnel(x) => {
                        ui::section(ui, t.t(if v.tunnels.iter().any(|y| y.id == x.id) { "ssh.tun.edit" } else { "ssh.tun.new" }));
                        field(ui, t.t("ssh.tun.label"), &mut x.label);
                        pick(ui, t.t("ssh.tun.host"), &mut x.host_id, &mut v.hosts.iter().map(|h| (h.id.clone(), h.label.clone())));
                        for (k, l) in [("local", "ssh.tun.local"), ("remote", "ssh.tun.remote"), ("dynamic", "ssh.tun.dynamic")] {
                            dh_core::ui::radio(ui, &mut x.kind, k.to_string(), t.t(l));
                        }
                        ui::help(ui, t.t(match x.kind.as_str() { "remote" => "ssh.tun.remoteHelp", "dynamic" => "ssh.tun.dynamicHelp", _ => "ssh.tun.localHelp" }));
                        field(ui, t.t(if x.kind == "remote" { "ssh.tun.remoteBind" } else { "ssh.tun.bind" }), &mut x.bind_address);
                        port(ui, t.t("ssh.tun.port"), &mut x.bind_port);
                        if !["127.0.0.1", "localhost", "::1", "[::1]"].contains(&x.bind_address.trim()) {
                            ui::notice(ui, P.warn, t.t("ssh.tun.exposed"));
                        }
                        if x.kind != "dynamic" {
                            field(ui, t.t(if x.kind == "remote" { "ssh.tun.localTarget" } else { "ssh.tun.target" }), &mut x.target_host);
                            port(ui, t.t("ssh.tun.port"), &mut x.target_port);
                        }
                        dh_core::ui::check(ui, &mut x.auto_start, t.t("ssh.tun.autoStart"));
                    }
                    Form::Name(package, n) => {
                        ui::section(ui, t.t(if *package { "ssh.snip.newPackage" } else { "ssh.group.new" }));
                        field(ui, t.t("ssh.host.label"), n);
                    }
                    Form::Quick(q, beside) => {
                        ui::section(ui, t.t("ssh.quick.title"));
                        let e = crate::hinted(ui, TextEdit::singleline(q).desired_width(f32::INFINITY), t.tx("nome salvo ou usuario@servidor:porta", "saved name or user@server:port"));
                        if ctx.memory(|m| m.focused().is_none()) {
                            e.request_focus();
                        }
                        let typed = quick(q);
                        let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        let low = q.trim().to_lowercase();
                        let mut go = None;
                        let list: Vec<&Host> = v.hosts.iter().filter(|h| low.is_empty() || h.label.to_lowercase().contains(&low) || h.hostname.to_lowercase().contains(&low)).take(12).collect();
                        for h in &list {
                            if ui.button(format!("{}   {}@{}:{}", h.label, h.username, h.hostname, h.port)).clicked() {
                                go = Some((*h).clone());
                            }
                        }
                        if let Some(h) = &typed
                            && ui.button(format!("{} {}@{}:{}", t.t("ssh.connect"), h.username, h.hostname, h.port)).clicked()
                        {
                            go = typed.clone();
                        }
                        let on_enter = meant(q, &v.hosts);
                        if on_enter.is_none() && !low.is_empty() && !list.is_empty() {
                            ui::help(ui, t.tx("Mais de um servidor combina: escolha na lista.", "More than one server matches: choose from the list."));
                        }
                        if enter {
                            go = go.or(on_enter);
                        }
                        if let Some(h) = go {
                            let b = *beside;
                            extra = Some(Box::new(move |me| me.connect(h, b)));
                        }
                    }
                    Form::Serial(s, ports) => {
                        ui::section(ui, t.t("ssh.serial.title"));
                        ui::help(ui, t.t("ssh.serial.help"));
                        if ports.is_empty() {
                            ui::notice(ui, P.warn, t.t("ssh.serial.none"));
                        }
                        pick(ui, t.t("ssh.serial.port"), &mut s.port, &mut ports.iter().map(|(p, n)| (p.clone(), if n.is_empty() || n.contains(p.as_str()) { format!("{p} {n}") } else { format!("{p}  {n}") })));
                        ui.horizontal(|ui| {
                            ui.label(t.t("ssh.serial.baud"));
                            ui.add(egui::DragValue::new(&mut s.baud).range(50..=4_000_000));
                            for b in [9600, 38400, 115_200] {
                                dh_core::ui::choice(ui, &mut s.baud, b, b.to_string());
                            }
                        });
                        dh_core::ui::fold(t.tx("Mais opções", "More options")).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(t.t("ssh.serial.dataBits"));
                                (5..=8).for_each(|b| _ = dh_core::ui::choice(ui, &mut s.data_bits, b, b.to_string()));
                            });
                            ui.horizontal(|ui| {
                                ui.label(t.t("ssh.serial.parity"));
                                [t.t("ssh.none"), t.tx("Ímpar", "Odd"), t.tx("Par", "Even"), t.tx("Marca (1)", "Mark"), t.tx("Espaço (0)", "Space")].iter().enumerate().for_each(|(i, l)| _ = dh_core::ui::choice(ui, &mut s.parity, i as u8, *l));
                            });
                            ui.horizontal(|ui| {
                                ui.label(t.t("ssh.serial.stopBits"));
                                ["1", "1.5", "2"].iter().enumerate().for_each(|(i, l)| _ = dh_core::ui::choice(ui, &mut s.stop, i as u8, *l));
                            });
                            ui.horizontal(|ui| {
                                ui.label(t.t("ssh.serial.flow"));
                                [t.t("ssh.none"), "XON/XOFF", "RTS/CTS"].iter().enumerate().for_each(|(i, l)| _ = dh_core::ui::choice(ui, &mut s.flow, i as u8, *l));
                            });
                            ui.horizontal(|ui| {
                                ui.label(t.t("ssh.serial.newline"));
                                [("\r", "CR"), ("\n", "LF"), ("\r\n", "CRLF")].iter().for_each(|(b, l)| _ = dh_core::ui::choice(ui, &mut s.newline, *b, *l));
                            });
                            dh_core::ui::check(ui, &mut s.echo, t.t("ssh.serial.echo"));
                        });
                    }
                    Form::Settings(s) => {
                        ui::section(ui, t.t("ssh.set.title"));
                        ui.label(RichText::new(t.t("ssh.set.mode")).color(P.muted));
                        for (k, l, h) in [("simple", "ssh.set.modeSimple", "ssh.set.modeSimpleHelp"), ("classic", "ssh.set.modeClassic", "ssh.set.modeClassicHelp")] {
                            dh_core::ui::radio(ui, &mut s.key_mode, k.to_string(), t.t(l));
                            ui::help(ui, t.t(h));
                        }
                        dh_core::ui::check(ui, &mut s.command_box, t.t("ssh.set.commandBox"));
                        ui::help(ui, t.t("ssh.set.commandBoxHelp"));
                        pick(ui, t.t("ssh.set.font"), &mut s.font, &mut [(String::new(), t.tx("Padrão do DarkHub", "DarkHub's own").to_string())].into_iter().chain(FONTS.iter().filter(|f| font_file(f.1).is_some()).map(|f| (f.0.to_string(), f.0.to_string()))));
                        ui.add(egui::Slider::new(&mut s.font_size, 8.0..=32.0).step_by(1.0).text(t.t("ssh.set.fontSize")));
                        ui.add(egui::Slider::new(&mut s.line_height, 1.0..=2.0).text(t.t("ssh.set.lineHeight")));
                        ui::help(ui, t.t("ssh.set.zoomHelp"));
                        pick(ui, t.t("ssh.set.defaultTheme"), &mut s.default_theme_id, &mut term::THEMES.iter().map(|x| (x.id.to_string(), x.name.to_string())));
                        ui.horizontal(|ui| {
                            ui.label(t.t("ssh.set.cursor"));
                            for (k, l) in [("block", "ssh.set.block"), ("bar", "ssh.set.bar"), ("underline", "ssh.set.underline")] {
                                dh_core::ui::choice(ui, &mut s.cursor_style, k.to_string(), t.t(l));
                            }
                            dh_core::ui::check(ui, &mut s.cursor_blink, t.t("ssh.set.blink"));
                        });
                        ui.add(egui::Slider::new(&mut s.scrollback, 500..=200_000).logarithmic(true).text(t.t("ssh.set.scrollback")));
                        dh_core::ui::check(ui, &mut s.copy_on_select, t.t("ssh.set.copyOnSelect")).on_hover_text(t.t("ssh.set.copyOnSelectHelp"));
                        dh_core::ui::check(ui, &mut s.right_click_paste, t.t("ssh.set.rightClick"));
                        dh_core::ui::check(ui, &mut s.confirm_paste, t.t("ssh.set.confirmPaste")).on_hover_text(t.t("ssh.set.confirmPasteHelp"));
                        dh_core::ui::check(ui, &mut s.confirm_close, t.t("ssh.set.confirmClose"));
                        dh_core::ui::check(ui, &mut s.bell, t.t("ssh.set.bell"));
                        dh_core::ui::check(ui, &mut s.log_by_default, t.t("ssh.set.logDefault")).on_hover_text(t.t("ssh.set.logDefaultHelp"));
                    }
                    Form::Run(s, values, to) => {
                        ui::section(ui, &t.t("ssh.snip.runTitle").replace("{n}", &s.name));
                        for (n, x) in values.iter_mut() {
                            field(ui, n, x);
                        }
                        ui.label(RichText::new(t.t("ssh.snip.pickTargets").replace("{n}", &s.name)).color(P.muted));
                        for (n, tab) in self.tabs.iter().enumerate() {
                            let Tab::Term(x) = tab else { continue };
                            for p in x.panes.iter().filter(|p| p.s.live()) {
                                let mut on = to.contains(&p.id);
                                if dh_core::ui::check(ui, &mut on, format!("{}. {}", n + 1, p.s.title)).changed() {
                                    if on { to.push(p.id) } else { to.retain(|i| *i != p.id) }
                                }
                            }
                        }
                        ui::help(ui, &t.t("ssh.snip.targets").replace("{n}", &to.len().to_string()));
                        match render(s, values) {
                            Ok(b) => _ = ui.label(RichText::new(String::from_utf8_lossy(&b).replace('\r', "\n")).font(theme::mono(11.5)).color(P.soft)),
                            Err(e) => ui::notice(ui, P.bad, e.of(t)),
                        }
                    }
                    Form::Import(_, a) => {
                        ui::section(ui, t.t("ssh.import.title"));
                        let f = r"~\.ssh\config";
                        ui.label(if a.new.is_empty() { t.t("ssh.import.nothing").replace("{f}", f) } else { t.t("ssh.import.preview").replace("{n}", &a.new.len().to_string()).replace("{f}", f).replace("{s}", &a.known.to_string()) });
                        for w in &a.warn {
                            ui.label(RichText::new(w.of(t)).color(P.warn));
                        }
                        for h in a.new.iter().take(50) {
                            let via = a.new.iter().chain(&v.hosts).find(|j| j.id == h.jump_host_id).map_or(String::new(), |j| format!("  {} {}", t.t("ssh.host.via"), j.label));
                            ui.label(RichText::new(format!("{}  {}@{}:{}{via}", h.label, h.username, h.hostname, h.port)).font(theme::mono(11.5)));
                        }
                        ui::help(ui, t.t("ssh.import.keys"));
                    }
                    Form::Paste(id, text) => {
                        let n = text.trim_end().lines().count();
                        if n < 2 {
                            ui::section(ui, t.tx("Colar e executar?", "Paste and run?"));
                            ui.label(t.tx("O texto termina com uma quebra de linha: vai rodar no servidor assim que for colado. Confira antes:", "The text ends with a line break: it will run on the server as soon as it is pasted. Check it first:"));
                        } else {
                            ui::section(ui, &t.t("ssh.paste.title").replace("{n}", &n.to_string()));
                            ui.label(t.t("ssh.paste.text"));
                        }
                        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| ui.add(TextEdit::multiline(text).font(theme::mono(11.5)).desired_width(f32::INFINITY)));
                        let id = *id;
                        if self.pane(id).is_some_and(|(x, _)| x.all) {
                            ui::notice(ui, P.warn, t.t("ssh.paste.broadcast"));
                        }
                        let mut paste = |text: String| {
                            extra = Some(Box::new(move |me| {
                                if let Some((x, k)) = me.pane(id) {
                                    Self::paste_in(x, k, &text);
                                }
                            }))
                        };
                        ui.horizontal(|ui| {
                            if ui::danger(ui, t.t("ssh.paste.all"), true).clicked() {
                                paste(text.clone());
                            }
                            if ui::button(ui, if n < 2 { t.tx("Colar sem executar", "Paste without running") } else { t.t("ssh.paste.oneLine") }, true).clicked() {
                                paste(text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" "));
                            }
                        });
                    }
                }
            });
            if let Some(Err(e)) = &self.msg {
                ui::notice(ui, P.bad, e.of(t));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let label = match &form {
                    Form::Quick(..) | Form::Paste(..) => None,
                    Form::PublicKey(_) => Some(t.t("ssh.done")),
                    Form::NewKey { .. } => Some(t.t("ssh.key.generateBtn")),
                    Form::Serial(..) => Some(t.t("ssh.connect")),
                    Form::Run(..) => Some(t.t("ssh.snip.run")),
                    Form::Import(..) => Some(t.t("ssh.import.confirm")),
                    _ => Some(t.t("ssh.save")),
                };
                let can = match &form {
                    Form::Serial(s, _) => !s.port.is_empty(),
                    Form::Run(s, x, to) => !to.is_empty() && render(s, x).is_ok(),
                    Form::Import(_, a) => !a.new.is_empty(),
                    Form::Name(_, n) => !n.trim().is_empty(),
                    Form::NewKey { label, .. } => !label.trim().is_empty(),
                    _ => true,
                };
                ok = label.is_some_and(|l| ui::primary(ui, l, can).clicked());
                no = ui::button(ui, t.t("ssh.cancel"), true).clicked();
            });
        });
        if let Some(f) = extra {
            f(self);
            return;
        }
        if no || m.should_close() {
            self.msg = None;
            return;
        }
        if !ok {
            self.form = Some(form);
            return;
        }
        let done = match &form {
            Form::Host(h, tags) => {
                let h = Host { tags: tags.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(), ..h.clone() };
                self.change(|v| v.put_host(h))
            }
            Form::Key(c, s, p) => self.change(|v| v.put_credential(c.clone(), s, p)),
            Form::NewKey { label, rsa, pass } => {
                let (l, r, p) = (label.trim().to_string(), *rsa, pass.clone());
                self.newkey.start(ctx, move || Ok((l.clone(), new_key(r, &format!("{l}@darkhub"), &p)?, p)));
                true
            }
            Form::PublicKey(_) => true,
            Form::Snippet(s) => self.change(|v| v.put_snippet(s.clone())),
            Form::Tunnel(x) => self.change(|v| v.put_tunnel(x.clone())),
            Form::Name(package, n) => {
                let g = Group { name: n.trim().into(), ..Default::default() };
                self.change(|v| { if *package { v.snippet_packages.push(g) } else { v.groups.push(g) }; Ok(()) })
            }
            Form::Serial(s, _) => {
                let s = Session::serial(self.env(), s.clone());
                self.term_tab(s);
                true
            }
            Form::Settings(s) => {
                self.font(ctx, &s.font);
                let s = TermSettings { font: if self.fonts.contains(&s.font) { s.font.clone() } else { String::new() }, ..s.clone() };
                let ask = s.confirm_close;
                let ok = self.change(|v| { v.settings.terminal = s; Ok(()) });
                if ok {
                    self.tabs.iter().filter_map(|t| if let Tab::Term(x) = t { Some(&x.panes) } else { None }).flatten().for_each(|p| p.s.keep.set(ask));
                    self.tunnels.values().for_each(|r| r.keep.set(ask));
                }
                ok
            }
            Form::Run(s, x, to) => {
                if let Ok(b) = render(s, x) {
                    let mut n = 0;
                    for id in to {
                        if let Some((x, k)) = self.pane(*id).filter(|(x, k)| x.panes[*k].s.status() == Status::Open) {
                            x.panes[k].s.send(b.clone());
                            n += 1;
                        }
                    }
                    self.msg = Some(Ok(say!("Enviado para {} sessão(ões).", "Sent to {} session(s).", n)));
                }
                true
            }
            Form::Import(list, ..) => {
                let mut n = 0;
                let ok = self.change(|v| { n = add_config(v, list.clone()).new.len(); Ok(()) });
                if ok {
                    self.msg = Some(Ok(say!("{} hosts importados.", "{} hosts imported.", n)));
                }
                ok
            }
            Form::Quick(..) | Form::Paste(..) => true,
        };
        if !done {
            self.form = Some(form);
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(Ok(p)) = self.ports.poll() {
            let s = Serial { port: p.first().map(|p| p.0.clone()).unwrap_or_default(), ..Default::default() };
            self.form = Some(Form::Serial(s, p));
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
                    if self.change(|v| v.put_credential(c, &key, &pass)) {
                        self.form = self.env().vault().credential(&id).map(|c| Form::PublicKey(c.public_key.clone()));
                    }
                }
                Err(e) => self.msg = Some(Err(e)),
            }
        }
        if let Some(r) = self.config.poll() {
            match r.unwrap_or_else(|_| Err(say!("A leitura parou.", "Reading stopped."))) {
                Ok(l) => {
                    let a = add_config(&mut self.env().vault(), l.clone());
                    self.form = Some(Form::Import(l, a));
                }
                Err(e) => self.msg = Some(Err(e)),
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::T)) && self.form.is_none() {
            self.form = Some(Form::Quick(String::new(), None));
        }
        let n = self.tabs.len() + 1;
        let (back, next) = ctx.input_mut(|i| (i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab), i.consume_key(Modifiers::CTRL, Key::Tab)));
        if back || next {
            self.active = (self.active + if back { n - 1 } else { 1 }) % n;
        }
    }
}

fn font_file(name: &str) -> Option<PathBuf> {
    let user = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Fonts"));
    let win = std::env::var_os("SystemRoot").map(|d| PathBuf::from(d).join("Fonts"));
    [win, user].into_iter().flatten().map(|d| d.join(name)).find(|f| f.is_file())
}

/// `user@server:port` typed by hand.
fn quick(q: &str) -> Option<Host> {
    let q = q.trim().trim_start_matches("ssh://").trim_start_matches("ssh ").trim();
    let (user, rest) = q.rsplit_once('@').unwrap_or(("root", q));
    let (host, port) = match rest.rsplit_once(':') {
        // more than one colon without brackets is an IPv6 address
        Some((h, p)) if !h.contains(':') || h.ends_with(']') => (h, p.parse().ok()?),
        _ => (rest, 22),
    };
    (host_ok(host) && !user.is_empty() && !user.contains(char::is_whitespace) && port > 0).then(|| Host { label: host.into(), hostname: host.into(), port, username: user.into(), ..Default::default() })
}

/// What Enter connects to: a saved server said by name or address, then an address typed in full, then the only
/// one that matches. `None` when it could be more than one.
fn meant(q: &str, hosts: &[Host]) -> Option<Host> {
    let low = q.trim().to_lowercase();
    if low.is_empty() {
        return None;
    }
    let typed = quick(q);
    let one = |f: &dyn Fn(&Host) -> bool| {
        let mut l = hosts.iter().filter(|h| f(h));
        l.next().filter(|_| l.next().is_none()).cloned()
    };
    let same = |h: &Host| typed.as_ref().is_some_and(|t| t.hostname.eq_ignore_ascii_case(&h.hostname) && t.port == h.port && t.username == h.username);
    let address = low.contains(['@', '.', ':']);
    let partial = |h: &Host| h.label.to_lowercase().contains(&low) || h.hostname.to_lowercase().contains(&low);
    one(&|h| h.label.to_lowercase() == low)
        .or_else(|| one(&same))
        .or_else(|| one(&|h| h.hostname.eq_ignore_ascii_case(&low)))
        .or_else(|| typed.clone().filter(|_| address))
        .or_else(|| one(&partial))
        .or_else(|| typed.clone().filter(|_| !hosts.iter().any(partial)))
}

impl dh_core::Page for Ssh {
    fn start(&mut self, ctx: &egui::Context) {
        self.auto = true;
        self.load(ctx);
    }
    fn open_tab(&mut self, tab: &str) {
        self.part = match tab {
            "keys" => Part::Keys,
            "snippets" => Part::Snippets,
            "tunnels" => Part::Tunnels,
            "known" => Part::Known,
            _ => Part::Hosts,
        };
        self.open = Some(tab.into());
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        if !self.ready(&ctx) {
            ui::title(ui, t.t("ssh.title"), t.t("ssh.subtitle"));
            dh_core::ui::spinner(ui);
            return;
        }
        match self.open.take().as_deref() {
            Some("host") => self.form = Some(Form::Host(Host::default(), String::new())),
            Some("settings") => self.form = Some(Form::Settings(TermSettings::default())),
            _ => {}
        }
        self.poll(&ctx);
        if self.active == 0 {
            // the terminal needs the room
            ui::title(ui, t.t("ssh.title"), t.tx("Servidores, chaves, terminal com abas e divisão, SFTP, comandos salvos e túneis em um só lugar.", "Servers, keys, terminal with tabs and splits, SFTP, saved commands and tunnels in one place."));
            if self.other {
                ui.horizontal_wrapped(|ui| {
                    ui.label(t.tx("A edição Electron também tem um cofre de SSH neste PC.", "The Electron edition also has an SSH vault on this PC."));
                    if ui::button(ui, t.tx("Juntar a este", "Add it to this one"), !self.bring.running()).on_hover_text(t.tx("Copia hosts, chaves, comandos salvos e túneis para cá. O que já está aqui fica, e o cofre de lá não é alterado.", "Copies hosts, keys, saved commands and tunnels here. What is already here stays, and the other vault is not changed.")).clicked() {
                        let (s, old) = (self.env().store.clone(), self.electron.clone());
                        self.bring.start(&ctx, move || bring(&mut lock(&s), &old));
                    }
                });
            }
        }
        if !self.tabs.is_empty() {
            let mut close = None;
            ui.horizontal_wrapped(|ui| {
                let mut tab = |ui: &mut Ui, i: usize, label: &str| {
                    if ui.add(egui::Button::new(label).selected(self.active == i)).clicked() {
                        self.active = i;
                    }
                };
                tab(ui, 0, t.t("ssh.tab.vault"));
                for (i, x) in self.tabs.iter().enumerate() {
                    let name = match x {
                        Tab::Term(x) => x.panes.iter().map(|p| p.s.title.as_str()).collect::<Vec<_>>().join(" | "),
                        Tab::Files(f) => f.title.clone(),
                        Tab::Editor(e) => e.title(),
                    };
                    tab(ui, i + 1, &name);
                    if dh_core::ui::icon_button(ui, "X", &t.t("ssh.tab.close").replace("{n}", &name)).clicked() {
                        close = Some(i);
                    }
                }
            });
            if let Some(i) = close {
                self.close(i, t);
            }
            ui.add_space(4.0);
        }
        if self.form.is_none()
            && let Some(m) = &self.msg
        {
            match m {
                Ok(s) => ui::notice(ui, P.ok, s.of(t)),
                Err(s) => ui::notice(ui, P.bad, s.of(t)),
            }
        }
        // an editor whose connection dropped goes on with a newer one to the same server
        if let Some(Tab::Editor(e)) = self.active.checked_sub(1).and_then(|i| self.tabs.get(i))
            && e.link().closed()
            && let Some(r) = self.tabs.iter().find_map(|x| if let Tab::Files(f) = x { f.alive(e.link()) } else { None })
            && let Some(Tab::Editor(e)) = self.tabs.get_mut(self.active - 1)
        {
            e.attach(r);
        }
        match self.active.checked_sub(1) {
            None => self.vault(ui, t),
            Some(i) => match &mut self.tabs[i] {
                Tab::Term(_) => self.terminal(ui, t, i),
                Tab::Files(f) => {
                    f.show(ui, t);
                    if let Some(e) = f.edit.take().and_then(|p| f.editor(p, &ctx)) {
                        self.tabs.push(Tab::Editor(Box::new(e)));
                        self.active = self.tabs.len();
                    }
                }
                Tab::Editor(e) => e.show(ui, t),
            },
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

#[cfg(test)]
impl Ssh {
    /// Steps of the test that takes pictures.
    pub(super) fn scene(&mut self, step: usize, env: &Env, h: &Host, ctx: &egui::Context) {
        match step {
            0 => {
                self.env = Some(env.clone());
                self.connect(h.clone(), None);
                self.connect(h.clone(), Some(false));
            }
            1 => {
                let Tab::Term(x) = &self.tabs[0] else { unreachable!() };
                let l = lock(&x.panes[0].s.link).clone().expect("connected");
                self.tabs.push(Tab::Files(Box::new(Files::new(l, ctx))));
                self.active = 2;
            }
            2 => {
                let Tab::Files(f) = &self.tabs[1] else { unreachable!() };
                let e = f.editor("/home/notas.txt".into(), ctx).expect("connected");
                self.tabs.push(Tab::Editor(Box::new(e)));
                self.active = 3;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_connect() {
        let q = |s| quick(s).map(|h| (h.username, h.hostname, h.port));
        assert_eq!(q("ssh eu@srv.lan:2222"), Some(("eu".into(), "srv.lan".into(), 2222)));
        assert_eq!(q("10.0.0.1"), Some(("root".into(), "10.0.0.1".into(), 22)));
        assert_eq!(q("a@fe80::1"), Some(("a".into(), "fe80::1".into(), 22)));
        assert_eq!(q("a@[fe80::1]:23"), Some(("a".into(), "[fe80::1]".into(), 23)));
        for bad in ["", "a b", "x@-oProxy", "h:99999", "h:0"] {
            assert_eq!(q(bad), None, "{bad}");
        }
    }

    #[test]
    fn enter_never_guesses_between_servers() {
        let h = |l: &str, n: &str| Host { label: l.into(), hostname: n.into(), username: "eu".into(), ..Default::default() };
        let all = [h("web-old", "10.0.0.10"), h("web", "10.0.0.1"), h("banco", "db.lan"), h("web-new", "10.0.0.11")];
        let m = |q| meant(q, &all).map(|h| (h.label, h.username));
        let ok = |l: &str, u: &str| Some((l.to_string(), u.to_string()));
        assert_eq!(m("WEB"), ok("web", "eu"), "the exact name, not the first that has it");
        assert_eq!(m("10.0.0.1"), ok("web", "eu"));
        assert_eq!(m("eu@10.0.0.1"), ok("web", "eu"), "the saved one, with its password");
        assert_eq!(m("adm@10.0.0.1"), ok("10.0.0.1", "adm"));
        assert_eq!(m("10.0.0.2"), ok("10.0.0.2", "root"));
        assert_eq!((m("we"), m(""), m("ban")), (None, None, ok("banco", "eu")));
        assert_eq!(m("novo"), ok("novo", "root"));
    }
}
