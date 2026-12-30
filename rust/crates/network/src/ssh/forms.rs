//! What the person fills in: servers, keys, commands, tunnels, and the questions of connections.
use super::conn::*;
use super::look;
use super::page::{Ssh, Tab};
use super::parts::tunnel_path;
use super::term;
use super::vault::*;
use crate::{Say, lock, say};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui;
use eframe::egui::{self, Key, Modifiers, Response, RichText, Sense, TextEdit, Ui, vec2};

pub(super) enum Form {
    /// The server, its tags as typed, how it signs in and a password typed here.
    Host(Box<Host>, String, Entry, String),
    Key(Credential, String, String),
    NewKey { label: String, rsa: bool, pass: String },
    PublicKey(String),
    Snippet(Snippet),
    Tunnel(Tunnel),
    /// A group (false) or a snippet package (true), its name, and its id when it is only renamed.
    Name(bool, String, String),
    /// What was typed; `Some`: beside the open terminal, true puts it below; the line chosen with the arrows.
    Quick(String, Option<bool>, Option<usize>),
    Serial(Serial, Vec<(String, String)>),
    Run(Snippet, Vec<(String, String)>, Vec<u64>),
    /// From which program, all its servers, and what of them is new.
    Import(&'static str, Vec<Host>, Added),
    Paste(u64, String),
}
/// How a server lets the person in.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Entry {
    Ask,
    Password,
    Saved,
}
impl Form {
    pub fn host(h: Host) -> Self {
        let tags = h.tags.join(", ");
        let how = if h.credential_id.is_empty() { Entry::Ask } else { Entry::Saved };
        Self::Host(Box::new(h), tags, how, String::new())
    }
}

pub(super) struct Question {
    pub ask: String,
    pub text: String,
    pub action: String,
    pub yes: Box<dyn FnOnce(&mut Ssh)>,
}

fn field(ui: &mut Ui, label: &str, s: &mut String) -> Response {
    let l = ui.label(RichText::new(label).size(12.0).color(P.muted));
    ui.add(TextEdit::singleline(s).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))).labelled_by(l.id)
}
fn secret(ui: &mut Ui, label: &str, s: &mut String) -> Response {
    let l = ui.label(RichText::new(label).size(12.0).color(P.muted));
    ui.add(TextEdit::singleline(s).password(true).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))).labelled_by(l.id)
}
fn pick(ui: &mut Ui, label: &str, value: &mut String, list: impl Iterator<Item = (String, String)>) {
    let l = ui.label(RichText::new(label).size(12.0).color(P.muted));
    let list: Vec<_> = list.collect();
    let now = list.iter().find(|x| x.0 == *value).map_or("--", |x| &x.1);
    ui::combo(label).selected_text(now).width(ui.available_width()).show_ui(ui, |ui| {
        for (id, n) in &list {
            ui::choice(ui, value, id.clone(), n);
        }
    }).response.labelled_by(l.id);
}
fn port(ui: &mut Ui, label: &str, p: &mut u16) {
    let l = ui.label(RichText::new(label).size(12.0).color(P.muted));
    ui.add_sized([ui.available_width(), 30.0], egui::DragValue::new(p).range(0..=65535)).labelled_by(l.id);
}
/// Two fields beside each other; `part`: how much of the line is of the first.
fn two(ui: &mut Ui, part: f32, a: impl FnOnce(&mut Ui), b: impl FnOnce(&mut Ui)) {
    let all = ui.available_width() - 12.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.vertical(|ui| { ui.set_width(all * part); a(ui) });
        ui.vertical(|ui| { ui.set_width(all * (1.0 - part)); b(ui) });
    });
}
/// Name and icon at the top of a form.
pub(super) fn title(ui: &mut Ui, icon: &'static str, text: &str) {
    let tint = ui::here(ui.ctx()).tint;
    ui.horizontal(|ui| {
        ui::glyph(ui, icon, tint, 34.0);
        ui.add_space(4.0);
        ui.label(RichText::new(text).font(theme::display(17.0)).color(P.strong));
    });
    ui.add_space(4.0);
}
/// One value from a few, on one line with its name.
fn chips<T: PartialEq + Clone>(ui: &mut Ui, label: &str, now: &mut T, all: &[(T, &str)]) {
    ui.horizontal_wrapped(|ui| {
        ui.add_sized([110.0, 26.0], egui::Label::new(RichText::new(label).size(12.5).color(P.soft)).halign(egui::Align::Min));
        for (v, name) in all {
            ui::choice(ui, now, v.clone(), *name);
        }
    });
}

impl Ssh {
    // Questions from connections

    pub(super) fn prompts(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some((id, kind)) = lock(&self.env().asks).first().map(|a| (a.id, a.kind.clone())) else { return };
        if self.asked != id {
            self.asked = id;
            self.answer.clear();
            self.keep_password = false;
        }
        let r: Option<Option<Vec<String>>> = match kind {
            AskKind::HostKey { host, kind, fingerprint, old } => {
                let changed = old.is_some();
                let m = ui::modal(ctx, egui::Id::unique("ssh-hostkey")).show(ctx, |ui| {
                    ui.set_width(500.0);
                    ui.horizontal(|ui| {
                        ui::glyph(ui, if changed { "ShieldAlert" } else { "Fingerprint" }, if changed { P.bad } else { ui::here(ctx).tint }, 34.0);
                        ui.add_space(4.0);
                        ui.label(RichText::new(t.t(if changed { "ssh.hk.mismatchTitle" } else { "ssh.hk.unknownTitle" })).font(theme::display(17.0)).color(P.strong));
                    });
                    ui.add_space(4.0);
                    ui.label(t.t(if changed { "ssh.hk.mismatchText" } else { "ssh.hk.unknownText" }).replace("{h}", &host));
                    let mut rows = vec![(t.tx("Tipo", "Type").into(), kind)];
                    if let Some(o) = old {
                        rows.push((t.tx("Confiada antes", "Trusted before").into(), o));
                    }
                    rows.push((t.tx("Apresentada agora", "Shown now").into(), fingerprint));
                    ui::facts(ui, "hostkey", &rows);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let yes = if changed { ui::risk(ui, "ShieldAlert", t.t("ssh.hk.replace"), true) } else { ui::go(ui, "ShieldCheck", t.t("ssh.hk.trust"), true) };
                        (yes.clicked(), ui::button(ui, t.t("ssh.hk.reject"), true).clicked())
                    })
                    .inner
                });
                if m.inner.0 { Some(Some(vec![])) } else { (m.inner.1 || m.should_close()).then_some(None) }
            }
            AskKind::Password { host, wrong, keep } => {
                self.answer.resize(1, String::new());
                let help = if wrong { t.tx("O servidor recusou essa senha. Tente de novo.", "The server refused that password. Try again.") } else { "" };
                let more = keep.then_some((&mut self.keep_password, t.tx("Salvar neste PC, criptografada", "Save on this PC, encrypted")));
                password(ctx, t, &t.t("ssh.pw.title").replace("{h}", &host), help, &mut self.answer[0], more).map(|ok| ok.then(|| {
                    let mut a = std::mem::take(&mut self.answer);
                    if self.keep_password {
                        a.push(String::new()); // a second answer: keep it
                    }
                    a
                }))
            }
            AskKind::Form { host, text, fields } => {
                self.answer.resize(fields.len(), String::new());
                let m = ui::modal(ctx, egui::Id::unique("ssh-2fa")).show(ctx, |ui| {
                    ui.set_width(420.0);
                    title(ui, "ShieldCheck", t.t("ssh.auth.title"));
                    ui.label(RichText::new(host).color(P.muted));
                    if !text.is_empty() {
                        ui.label(text);
                    }
                    let mut enter = false;
                    for (i, (q, echo)) in fields.iter().enumerate() {
                        let l = ui.label(q);
                        let e = ui.add(TextEdit::singleline(&mut self.answer[i]).password(!echo).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))).labelled_by(l.id);
                        enter |= i + 1 == fields.len() && e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if i == 0 && ui.memory(|m| m.focused().is_none()) && !enter {
                            e.request_focus();
                        }
                    }
                    ui.add_space(6.0);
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

    pub(super) fn forms(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(mut form) = self.form.take() else { return };
        let v = self.env().vault();
        let (mut ok, mut no, mut and_connect) = (false, false, false);
        let mut extra: Option<Box<dyn FnOnce(&mut Ssh)>> = None;
        let last = std::cell::Cell::new(false);
        let fresh = std::mem::take(&mut self.fresh);
        if let (Form::Key(c, s, _), Some(r)) = (&mut form, self.picked.poll()) {
            match r {
                // the key that was being chosen is not the password of what is typed now
                _ if c.kind != "ssh_key" => {}
                Ok(k) => *s = k,
                Err(e) => self.msg = Some(Err(e)),
            }
        }
        let m = ui::modal(ctx, egui::Id::unique("ssh-form")).show(ctx, |ui| {
            ui.set_width(540.0);
            ui.add_enabled_ui(!self.saving, |ui| {
                egui::ScrollArea::vertical().max_height(ctx.content_rect().height() - 170.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    // Enter in the last thing typed saves, as in any form
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    let done = |r: Response| if enter && r.lost_focus() { last.set(true) };
                    match &mut form {
                        Form::Host(h, tags, how, pass) => {
                            let old = v.host(&h.id).is_some();
                            title(ui, look::os_icon(&h.os_icon), if old { t.tx("Editar servidor", "Edit server") } else { t.tx("Novo servidor", "New server") });
                            two(ui, 0.76, |ui| {
                                let r = field(ui, t.t("ssh.host.address"), &mut h.hostname);
                                if fresh && !old {
                                    r.request_focus();
                                }
                                done(r);
                            }, |ui| port(ui, t.t("ssh.host.port"), &mut h.port));
                            two(ui, 0.5, |ui| done(field(ui, t.t("ssh.host.username"), &mut h.username)), |ui| done(field(ui, t.tx("Nome (opcional)", "Name (optional)"), &mut h.label)));
                            ui.add_space(2.0);
                            ui.label(RichText::new(t.tx("Como entrar", "How to sign in")).size(12.0).color(P.muted));
                            ui.horizontal(|ui| {
                                ui::choice(ui, how, Entry::Ask, t.tx("Perguntar a senha", "Ask for the password"));
                                ui::choice(ui, how, Entry::Password, t.tx("Salvar a senha", "Save the password"));
                                if !v.credentials.is_empty() {
                                    ui::choice(ui, how, Entry::Saved, t.tx("Senha ou chave salva", "Saved password or key"));
                                }
                            });
                            match how {
                                Entry::Ask => _ = ui::help(ui, t.tx("A senha é pedida a cada conexão. Para usar uma chave SSH, guarde-a antes em Senhas e chaves.", "The password is asked on every connection. To use an SSH key, save it first in Passwords and keys.")),
                                Entry::Password => {
                                    let r = ui.add(TextEdit::singleline(pass).password(true).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0)));
                                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::PasswordInput, true, t.t("ssh.key.password")));
                                    done(r);
                                    ui::help(ui, t.tx("Fica criptografada pelo Windows, só para este usuário.", "Encrypted by Windows, only for this user."));
                                }
                                Entry::Saved => {
                                    if v.credential(&h.credential_id).is_none() {
                                        h.credential_id = v.credentials.first().map(|c| c.id.clone()).unwrap_or_default();
                                    }
                                    let l = ui.label("");
                                    ui::combo("credential").selected_text(v.credential(&h.credential_id).map_or("--", |c| &c.label)).width(ui.available_width()).show_ui(ui, |ui| {
                                        for c in &v.credentials {
                                            ui::choice(ui, &mut h.credential_id, c.id.clone(), &c.label);
                                        }
                                    }).response.labelled_by(l.id);
                                    ctx.accesskit_node_builder(l.id, |n| n.set_label(t.t("ssh.host.credential")));
                                }
                            }
                            ui.add_space(4.0);
                            ui::fold(t.tx("Mais opções", "More options")).show(ui, |ui| {
                                two(ui, 0.5, |ui| pick(ui, t.t("ssh.host.group"), &mut h.group_id, [(String::new(), t.t("ssh.host.noGroup").to_string())].into_iter().chain(v.groups.iter().map(|c| (c.id.clone(), c.name.clone())))), |ui| {
                                    // "linux" and nothing are the same here: found out by itself when it connects
                                    let known = std::iter::once((String::new(), t.tx("Descobrir sozinho", "Find out by itself").to_string()));
                                    pick(ui, t.t("ssh.host.os"), &mut h.os_icon, known.chain(look::SYSTEMS.iter().map(|s| (s.to_string(), look::os_name(s, t).to_string()))));
                                });
                                done(field(ui, t.t("ssh.host.tags"), tags));
                                pick(ui, t.t("ssh.host.jump"), &mut h.jump_host_id, [(String::new(), t.t("ssh.host.direct").to_string())].into_iter().chain(v.hosts.iter().filter(|x| x.id != h.id).map(|c| (c.id.clone(), c.label.clone()))));
                                ui::help(ui, t.tx("A conexão passa por esse servidor antes de chegar ao destino (ProxyJump).", "The connection goes through this server before reaching the target (ProxyJump)."));
                                two(ui, 0.5, |ui| pick(ui, t.t("ssh.host.startup"), &mut h.startup_snippet_id, [(String::new(), t.t("ssh.none").to_string())].into_iter().chain(v.snippets.iter().map(|c| (c.id.clone(), c.name.clone())))), |ui| pick(ui, t.t("ssh.host.theme"), &mut h.theme_id, std::iter::once((String::new(), t.tx("O mesmo da aba Terminal", "Same as the Terminal tab").to_string())).chain(term::THEMES.iter().map(|x| (x.id.to_string(), x.name.to_string())))));
                                two(ui, 0.5, |ui| _ = field(ui, t.t("ssh.host.charset"), &mut h.charset), |ui| {
                                    let mut s = h.keepalive_interval_ms / 1000;
                                    let l = ui.label(RichText::new(t.t("ssh.host.keepalive")).size(12.0).color(P.muted));
                                    ui.add_sized([ui.available_width(), 30.0], egui::DragValue::new(&mut s).range(0..=300).suffix(" s")).labelled_by(l.id);
                                    h.keepalive_interval_ms = s * 1000;
                                });
                                ui.add_space(4.0);
                                ui::setting(ui, "FileText", t.t("ssh.host.log"), t.t("ssh.host.logHelp"), |ui| ui::switch(ui, &mut h.log_session, t.t("ssh.host.log")));
                                ui::setting(ui, "Fingerprint", t.t("ssh.host.agentForward"), t.t("ssh.host.agentForwardHelp"), |ui| ui::switch(ui, &mut h.agent_forward, t.t("ssh.host.agentForward")));
                            });
                        }
                        Form::Key(c, text, pass) => {
                            let old = v.credential(&c.id).is_some();
                            title(ui, if c.kind == "password" { "Lock" } else { "KeyRound" }, t.t(if old { "ssh.key.edit" } else { "ssh.key.new" }));
                            if !old {
                                let was = c.kind.clone();
                                ui.horizontal(|ui| {
                                    for (k, icon, l) in [("password", "Lock", "ssh.key.kind.password"), ("ssh_key", "KeyRound", "ssh.key.kind.key"), ("agent", "Fingerprint", "ssh.key.kind.agent")] {
                                        ui::choice(ui, &mut c.kind, k.to_string(), (ui::icon_image(icon, 14.0, P.soft), t.t(l)));
                                    }
                                });
                                if was != c.kind {
                                    // a password would be readable in the field of the key, and a key would go to servers as a password
                                    text.clear();
                                    pass.clear();
                                }
                                ui.add_space(4.0);
                            }
                            two(ui, 0.5, |ui| {
                                let r = field(ui, t.t("ssh.key.label"), &mut c.label);
                                if fresh && !old {
                                    r.request_focus();
                                }
                                done(r);
                            }, |ui| done(field(ui, t.tx("Usuário (opcional, no lugar do que está no servidor)", "User name (optional, instead of the one of the server)"), &mut c.username)));
                            match c.kind.as_str() {
                                "agent" => _ = ui::help(ui, t.t("ssh.key.agentHelp")),
                                "ssh_key" => {
                                    ui.horizontal(|ui| {
                                        let l = ui.label(RichText::new(t.t("ssh.key.private")).size(12.0).color(P.muted));
                                        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("ssh-key-label"), l.id));
                                        ui::at_right(ui, |ui| if ui::small(ui, (ui::icon_image("FolderOpen", 13.0, P.text), t.tx("Escolher arquivo", "Choose a file"))).clicked() {
                                            self.picked.open(ctx, |d| d.pick_file().map(|f| key_file(&f)));
                                        });
                                    });
                                    let l = ctx.data(|d| d.get_temp::<egui::Id>(egui::Id::unique("ssh-key-label"))).unwrap_or(egui::Id::NULL);
                                    ui.add(TextEdit::multiline(text).font(theme::mono(11.0)).desired_rows(6).desired_width(f32::INFINITY).hint_text(t.tx("Cole a chave privada aqui ou escolha o arquivo", "Paste the private key here or choose the file"))).labelled_by(l);
                                    done(secret(ui, t.t("ssh.key.passphrase"), pass));
                                }
                                _ => done(secret(ui, t.t("ssh.key.password"), text)),
                            }
                            if old && c.kind != "agent" {
                                ui::help(ui, t.t("ssh.key.keepSecret"));
                            }
                        }
                        Form::NewKey { label, rsa, pass } => {
                            title(ui, "KeyRound", t.t("ssh.key.generate"));
                            let r = field(ui, t.t("ssh.key.label"), label);
                            if fresh {
                                r.request_focus();
                            }
                            done(r);
                            ui.horizontal(|ui| {
                                ui::choice(ui, rsa, false, "Ed25519");
                                ui::choice(ui, rsa, true, "RSA 4096");
                            });
                            ui::help(ui, t.t("ssh.key.algoHelp"));
                            done(secret(ui, t.t("ssh.key.passphraseOpt"), pass));
                        }
                        Form::PublicKey(k) => {
                            title(ui, "CheckCircle2", t.tx("Chave criada", "Key created"));
                            ui.label(t.tx("Copie a chave pública para o arquivo ~/.ssh/authorized_keys do servidor:", "Copy the public key to the file ~/.ssh/authorized_keys of the server:"));
                            egui::Frame::new().fill(P.bg).corner_radius(8).inner_margin(12).show(ui, |ui| ui.add(egui::Label::new(RichText::new(k.as_str()).font(theme::mono(11.5))).wrap()));
                            if ui::act(ui, "Copy", t.t("ssh.copy"), true).clicked() {
                                ctx.copy_text(k.clone());
                            }
                        }
                        Form::Snippet(s) => {
                            title(ui, "Code", t.t(if v.snippets.iter().any(|x| x.id == s.id) { "ssh.snip.edit" } else { "ssh.snip.new" }));
                            let r = field(ui, t.t("ssh.snip.name"), &mut s.name);
                            if fresh && s.name.is_empty() {
                                r.request_focus();
                            }
                            let l = ui.label(RichText::new(t.t("ssh.snip.body")).size(12.0).color(P.muted));
                            ui.add(TextEdit::multiline(&mut s.body).font(theme::mono(12.0)).desired_rows(5).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0))).labelled_by(l.id);
                            ui::help(ui, t.t("ssh.snip.bodyHelp"));
                            for n in placeholders(&s.body) {
                                if !s.args_schema.iter().any(|a| a.name == n) {
                                    s.args_schema.push(Arg { name: n.clone(), ..Default::default() });
                                }
                                let a = s.args_schema.iter_mut().find(|a| a.name == n).expect("just added");
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&n).font(theme::mono(12.0)));
                                    crate::hinted(ui, TextEdit::singleline(&mut a.default), t.t("ssh.snip.default"));
                                    ui::check(ui, &mut a.raw, t.t("ssh.snip.raw")).on_hover_text(t.t("ssh.snip.rawHelp"));
                                });
                            }
                            if !v.snippet_packages.is_empty() {
                                pick(ui, t.t("ssh.snip.package"), &mut s.package_id, [(String::new(), t.t("ssh.snip.noPackage").to_string())].into_iter().chain(v.snippet_packages.iter().map(|c| (c.id.clone(), c.name.clone()))));
                            }
                            ui.add_space(2.0);
                            ui::setting(ui, "PlayCircle", t.tx("Executar ao conectar em qualquer servidor", "Run when connecting to any server"), "", |ui| ui::switch(ui, &mut s.run_on_connect, t.tx("Executar ao conectar em qualquer servidor", "Run when connecting to any server")));
                            let empty = s.unset();
                            if s.run_on_connect && !empty.is_empty() {
                                ui::notice(ui, P.warn, &t.tx("Ao conectar, este comando não roda enquanto faltar o valor padrão de: {l}.", "On connect, this command does not run while the default value is missing for: {l}.").replace("{l}", &empty.join(", ")));
                            }
                        }
                        Form::Tunnel(x) => {
                            title(ui, "Route", t.t(if v.tunnels.iter().any(|y| y.id == x.id) { "ssh.tun.edit" } else { "ssh.tun.new" }));
                            ui.horizontal(|ui| {
                                for (k, icon, l) in [("local", "ArrowRight", t.tx("Trazer para este PC", "Bring to this PC")), ("remote", "ArrowLeft", t.tx("Levar ao servidor", "Take to the server")), ("dynamic", "Globe", t.tx("Proxy SOCKS5", "SOCKS5 proxy"))] {
                                    ui::choice(ui, &mut x.kind, k.to_string(), (ui::icon_image(icon, 14.0, P.soft), l));
                                }
                            });
                            ui::help(ui, t.t(match x.kind.as_str() { "remote" => "ssh.tun.remoteHelp", "dynamic" => "ssh.tun.dynamicHelp", _ => "ssh.tun.localHelp" }));
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
                            tunnel_path(ui, t, &v, x, r, None, false);
                            ui.add_space(4.0);
                            two(ui, 0.5, |ui| pick(ui, t.t("ssh.tun.host"), &mut x.host_id, v.hosts.iter().map(|h| (h.id.clone(), h.label.clone()))), |ui| done(field(ui, t.t("ssh.tun.label"), &mut x.label)));
                            two(ui, 0.72, |ui| done(field(ui, t.t(if x.kind == "remote" { "ssh.tun.remoteBind" } else { "ssh.tun.bind" }), &mut x.bind_address)), |ui| port(ui, t.t("ssh.tun.port"), &mut x.bind_port));
                            if !["127.0.0.1", "localhost", "::1", "[::1]"].contains(&x.bind_address.trim()) {
                                ui::notice(ui, P.warn, t.t("ssh.tun.exposed"));
                            }
                            if x.kind != "dynamic" {
                                ui.push_id("target", |ui| two(ui, 0.72, |ui| done(field(ui, t.t(if x.kind == "remote" { "ssh.tun.localTarget" } else { "ssh.tun.target" }), &mut x.target_host)), |ui| port(ui, t.t("ssh.tun.port"), &mut x.target_port)));
                            }
                            ui.add_space(2.0);
                            ui::setting(ui, "Power", t.t("ssh.tun.autoStart"), "", |ui| ui::switch(ui, &mut x.auto_start, t.t("ssh.tun.autoStart")));
                        }
                        Form::Name(package, n, id) => {
                            match (id.is_empty(), *package) {
                                (true, p) => title(ui, "FolderPlus", t.t(if p { "ssh.snip.newPackage" } else { "ssh.group.new" })),
                                (_, true) => title(ui, "Edit3", t.tx("Renomear pacote", "Rename package")),
                                _ => title(ui, "Edit3", t.tx("Renomear grupo", "Rename group")),
                            }
                            let r = field(ui, t.t("ssh.host.label"), n);
                            if fresh {
                                r.request_focus();
                            }
                            done(r);
                        }
                        Form::Quick(q, beside, sel) => {
                            title(ui, "Terminal", t.t("ssh.quick.title"));
                            let e = ui::search(ui, q, t.tx("nome salvo ou usuario@servidor:porta", "saved name or user@server:port"), f32::INFINITY);
                            if fresh || ctx.memory(|m| m.focused().is_none()) && !enter {
                                e.request_focus();
                            }
                            if e.changed() {
                                *sel = None;
                            }
                            let typed = quick(q);
                            let low = q.trim().to_lowercase();
                            let list: Vec<&Host> = v.hosts.iter().filter(|h| low.is_empty() || h.label.to_lowercase().contains(&low) || h.hostname.to_lowercase().contains(&low)).take(50).collect();
                            if !list.is_empty() {
                                let (up, down) = ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown)));
                                let last = list.len() - 1;
                                *sel = match *sel {
                                    None if down => Some(0),
                                    Some(i) if down => Some((i + 1).min(last)),
                                    Some(i) if up => i.checked_sub(1),
                                    s => s.map(|i| i.min(last)),
                                };
                            }
                            // what Enter connects to is lit, so that it is never a surprise
                            let on_enter = sel.map(|i| list[i].clone()).or_else(|| meant(q, &v.hosts));
                            let mut go = None;
                            ui.add_space(4.0);
                            if let Some(h) = typed.as_ref().filter(|h| !low.is_empty() && !list.iter().any(|x| x.hostname == h.hostname && x.username == h.username && x.port == h.port)) {
                                let name = format!("{} {}@{}:{}", t.t("ssh.connect"), h.username, h.hostname, h.port);
                                let r = ui::row(ui, "typed", &name, on_enter.as_ref().is_some_and(|o| v.host(&o.id).is_none()), 40.0, |ui| {
                                    ui::icon(ui, "ArrowRight", 15.0, P.muted);
                                    ui::lines(ui, &format!("{}@{}:{}", h.username, h.hostname, h.port), "");
                                });
                                if r.clicked() {
                                    go = typed.clone();
                                }
                            }
                            egui::ScrollArea::vertical().id_salt("list").max_height(300.0).show(ui, |ui| for (i, h) in list.iter().enumerate() {
                                let on = on_enter.as_ref().is_some_and(|o| o.id == h.id);
                                let r = ui::row(ui, &h.id, &h.label, on, 44.0, |ui| {
                                    ui::icon(ui, look::os_icon(&h.os_icon), 16.0, P.muted);
                                    ui::lines(ui, &h.label, &format!("{}@{}:{}", h.username, h.hostname, h.port));
                                });
                                if *sel == Some(i) {
                                    r.scroll_to_me(None);
                                }
                                if r.clicked() {
                                    go = Some((*h).clone());
                                }
                            });
                            if on_enter.is_none() && !low.is_empty() && !list.is_empty() {
                                ui::help(ui, t.tx("Mais de um servidor combina: escolha na lista.", "More than one server matches: choose from the list."));
                            }
                            if enter && go.is_none() {
                                go = on_enter;
                            }
                            if let Some(h) = go {
                                let b = *beside;
                                extra = Some(Box::new(move |me| me.connect(h, b)));
                            }
                        }
                        Form::Serial(s, ports) => {
                            title(ui, "Usb", t.t("ssh.serial.title"));
                            ui::help(ui, t.t("ssh.serial.help"));
                            if ports.is_empty() {
                                ui::notice(ui, P.warn, t.t("ssh.serial.none"));
                            } else {
                                pick(ui, t.t("ssh.serial.port"), &mut s.port, ports.iter().map(|(p, n)| (p.clone(), if n.is_empty() || n.contains(p.as_str()) { format!("{p} {n}") } else { format!("{p}  {n}") })));
                            }
                            ui.add_space(2.0);
                            chips(ui, t.t("ssh.serial.baud"), &mut s.baud, &[(9600, "9600"), (38400, "38400"), (115_200, "115200")]);
                            ui.horizontal(|ui| {
                                ui.add_space(118.0);
                                ui.add(egui::DragValue::new(&mut s.baud).range(50..=4_000_000)).on_hover_text(t.t("ssh.serial.baud"));
                            });
                            ui::fold(t.tx("Mais opções", "More options")).show(ui, |ui| {
                                chips(ui, t.t("ssh.serial.dataBits"), &mut s.data_bits, &[(5, "5"), (6, "6"), (7, "7"), (8, "8")]);
                                chips(ui, t.t("ssh.serial.parity"), &mut s.parity, &[(0, t.t("ssh.none")), (1, t.tx("Ímpar", "Odd")), (2, t.tx("Par", "Even")), (3, t.tx("Marca (1)", "Mark")), (4, t.tx("Espaço (0)", "Space"))]);
                                chips(ui, t.t("ssh.serial.stopBits"), &mut s.stop, &[(0, "1"), (1, "1.5"), (2, "2")]);
                                chips(ui, t.t("ssh.serial.flow"), &mut s.flow, &[(0, t.t("ssh.none")), (1, "XON/XOFF"), (2, "RTS/CTS")]);
                                chips(ui, t.t("ssh.serial.newline"), &mut s.newline, &[("\r", "CR"), ("\n", "LF"), ("\r\n", "CRLF")]);
                                ui::check(ui, &mut s.echo, t.t("ssh.serial.echo"));
                            });
                        }
                        Form::Run(s, values, to) => {
                            title(ui, "PlayFill", &t.t("ssh.snip.runTitle").replace("{n}", &s.name));
                            for (n, x) in values.iter_mut() {
                                done(field(ui, n, x));
                            }
                            ui.label(RichText::new(t.tx("Em quais sessões", "In which sessions")).size(12.0).color(P.muted));
                            for (n, tab) in self.tabs.iter().enumerate() {
                                let Tab::Term(x) = tab else { continue };
                                for p in x.panes.iter().filter(|p| p.s.status() == Status::Open) {
                                    let mut on = to.contains(&p.id);
                                    if ui::check(ui, &mut on, format!("{}. {}", n + 1, p.s.title)).changed() {
                                        if on { to.push(p.id) } else { to.retain(|i| *i != p.id) }
                                    }
                                }
                            }
                            match render(s, values) {
                                Ok(b) => _ = egui::Frame::new().fill(P.bg).corner_radius(8).inner_margin(12).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(egui::Label::new(RichText::new(String::from_utf8_lossy(&b).replace('\r', "\n").trim_end()).font(theme::mono(11.5)).color(P.soft)).wrap());
                                }),
                                Err(e) => ui::notice(ui, P.bad, e.of(t)),
                            }
                        }
                        Form::Import(from, _, a) => {
                            title(ui, "Download", t.tx("Importar servidores", "Import servers"));
                            ui.label(match a.new.len() {
                                0 => t.tx("Nada novo no {f}: tudo o que há lá já está aqui.", "Nothing new in {f}: all that is there is already here.").replace("{f}", from),
                                n => t.tx("{n} servidores novos no {f}. {s} já estavam aqui.", "{n} new servers in {f}. {s} were already here.").replace("{n}", &n.to_string()).replace("{f}", from).replace("{s}", &a.known.to_string()),
                            });
                            for w in &a.warn {
                                ui.horizontal(|ui| {
                                    ui::icon(ui, "AlertTriangle", 14.0, P.warn);
                                    ui.add(egui::Label::new(RichText::new(w.of(t)).size(12.0).color(P.soft)).wrap());
                                });
                            }
                            egui::ScrollArea::vertical().id_salt("new").max_height(260.0).show(ui, |ui| for h in a.new.iter().take(200) {
                                let via = a.new.iter().chain(&v.hosts).find(|j| j.id == h.jump_host_id).map_or(String::new(), |j| format!("  {} {}", t.t("ssh.host.via"), j.label));
                                ui::row(ui, &h.id, &h.label, false, 40.0, |ui| {
                                    ui::icon(ui, "Server", 15.0, P.muted);
                                    ui::lines(ui, &h.label, &format!("{}@{}:{}{via}", h.username, h.hostname, h.port));
                                });
                            });
                            ui::help(ui, t.tx("Chaves não são copiadas. Adicione-as em Senhas e chaves e escolha-as nos servidores.", "Keys are not copied. Add them in Passwords and keys and choose them in the servers."));
                        }
                        Form::Paste(id, text) => {
                            let n = text.trim_end().lines().count();
                            if n < 2 {
                                title(ui, "Clipboard", t.tx("Colar e executar?", "Paste and run?"));
                                ui.label(t.tx("O texto termina com uma quebra de linha: vai rodar no servidor assim que for colado. Confira antes:", "The text ends with a line break: it will run on the server as soon as it is pasted. Check it first:"));
                            } else {
                                title(ui, "Clipboard", &t.t("ssh.paste.title").replace("{n}", &n.to_string()));
                                ui.label(t.t("ssh.paste.text"));
                            }
                            egui::ScrollArea::vertical().id_salt("text").max_height(220.0).show(ui, |ui| {
                                let r = ui.add(TextEdit::multiline(text).font(theme::mono(11.5)).desired_width(f32::INFINITY));
                                crate::named(&r, t.tx("Texto a colar", "Text to paste"));
                            });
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
            });
            if let Some(Err(e)) = &self.msg {
                ui::notice(ui, P.bad, e.of(t));
            }
            ui.add_space(8.0);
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
                let blank = matches!(&form, Form::Host(_, _, Entry::Password, p) if p.is_empty());
                let why = |r: Response| if blank { r.on_disabled_hover_text(t.tx("Digite a senha, ou escolha Perguntar a senha.", "Type the password, or choose Ask for the password.")) } else { r };
                let can = !self.saving && !blank && match &form {
                    Form::Host(h, ..) => !h.hostname.trim().is_empty(),
                    Form::Serial(s, _) => !s.port.is_empty(),
                    Form::Run(s, x, to) => !to.is_empty() && render(s, x).is_ok(),
                    Form::Import(_, _, a) => !a.new.is_empty(),
                    Form::Name(_, n, _) => !n.trim().is_empty(),
                    Form::NewKey { label, .. } => !label.trim().is_empty(),
                    _ => true,
                };
                // a new server is there to be used
                let new = matches!(&form, Form::Host(h, ..) if v.host(&h.id).is_none());
                if new {
                    and_connect = why(ui::go(ui, "Terminal", t.tx("Salvar e conectar", "Save and connect"), can)).clicked();
                    ok |= why(ui::button(ui, t.t("ssh.save"), can)).clicked();
                } else {
                    ok |= label.is_some_and(|l| why(ui::primary(ui, l, can)).clicked());
                }
                ok = (ok || last.get() || and_connect) && can;
                no = ui::button(ui, t.t("ssh.cancel"), !self.saving).clicked();
                if self.saving {
                    ui::spinner(ui);
                }
            });
        });
        if let Some(f) = extra {
            return f(self);
        }
        if !self.saving && (no || m.should_close()) {
            self.msg = None;
            return;
        }
        if !ok || self.saving {
            self.form = Some(form);
            return;
        }
        self.msg = None;
        // what is written stays on screen until it is safe on the disk
        let saved = |me: &mut Ssh, done: bool| {
            me.saving = false;
            if done {
                me.form = None;
            }
        };
        match &form {
            Form::Host(h, tags, how, pass) => {
                let mut h = Host { tags: tags.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(), ..Host::clone(h) };
                let pass = if *how == Entry::Password { pass.clone() } else { String::new() };
                if *how != Entry::Saved {
                    h.credential_id.clear();
                }
                let id = h.id.clone();
                self.saving = true;
                self.change(move |v| {
                    let id = h.id.clone();
                    v.put_host(h)?;
                    if pass.is_empty() { Ok(()) } else { v.remember(&id, &pass) }
                }, move |me, done| {
                    saved(me, done);
                    if done && and_connect && let Some(h) = me.env().vault().host(&id).cloned() {
                        me.connect(h, None);
                    }
                });
            }
            Form::Key(c, s, p) => {
                let (c, s, p) = (c.clone(), s.clone(), p.clone());
                self.saving = true;
                self.change(move |v| v.put_credential(c, &s, &p), saved);
            }
            Form::Snippet(s) => {
                let s = s.clone();
                self.saving = true;
                self.change(move |v| v.put_snippet(s), saved);
            }
            Form::Tunnel(x) => {
                let x = x.clone();
                self.saving = true;
                self.change(move |v| v.put_tunnel(x), saved);
            }
            Form::Name(package, n, id) => {
                let (package, n, id) = (*package, n.trim().to_string(), id.clone());
                self.saving = true;
                self.change(move |v| {
                    let list = if package { &mut v.snippet_packages } else { &mut v.groups };
                    match list.iter_mut().find(|g| g.id == id) {
                        Some(g) => g.name = n,
                        None => list.push(Group { name: n, ..Default::default() }),
                    }
                    Ok(())
                }, saved);
            }
            Form::Import(_, list, _) => {
                let (list, n) = (list.clone(), std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)));
                let got = n.clone();
                self.saving = true;
                self.change(move |v| {
                    got.store(add_config(v, list).new.len(), std::sync::atomic::Ordering::Relaxed);
                    Ok(())
                }, move |me, done| {
                    saved(me, done);
                    if done {
                        me.msg = Some(Ok(say!("{} servidores importados.", "{} servers imported.", n.load(std::sync::atomic::Ordering::Relaxed))));
                    }
                });
            }
            Form::NewKey { label, rsa, pass } => {
                let (l, r, p) = (label.trim().to_string(), *rsa, pass.clone());
                self.newkey.start(ctx, move || Ok((l.clone(), new_key(r, &format!("{l}@darkhub"), &p)?, p)));
                return;
            }
            Form::Serial(s, _) => {
                if self.room() {
                    let s = Session::serial(self.env(), s.clone());
                    self.term_tab(s);
                }
                return;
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
                    self.msg = Some(match n {
                        0 => Err(say!("Nada foi enviado: a sessão escolhida não está conectada.", "Nothing was sent: the chosen session is not connected.")),
                        1 => Ok(say!("Enviado para 1 sessão.", "Sent to 1 session.")),
                        n => Ok(say!("Enviado para {} sessões.", "Sent to {} sessions.", n)),
                    });
                }
                return;
            }
            Form::PublicKey(_) | Form::Quick(..) | Form::Paste(..) => return,
        }
        self.form = Some(form);
    }
}

fn key_file(f: &std::path::Path) -> Result<String, Say> {
    match std::fs::metadata(f) {
        Ok(m) if m.len() < 100_000 => Ok(std::fs::read_to_string(f).map_err(|_| say!("Esse arquivo não é uma chave privada.", "That file is not a private key."))?),
        Ok(_) => Err(say!("Esse arquivo não é uma chave privada.", "That file is not a private key.")),
        Err(e) => Err(e.into()),
    }
}

/// Asks for a password. `keep`: a box to tick under it. `Some(true)`: it was given.
pub(super) fn password(ctx: &egui::Context, t: &I18n, name: &str, text: &str, pw: &mut String, keep: Option<(&mut bool, &str)>) -> Option<bool> {
    let m = ui::modal(ctx, egui::Id::unique("ssh-password")).show(ctx, |ui| {
        ui.set_width(400.0);
        title(ui, "Lock", name);
        if !text.is_empty() {
            ui.label(text);
        }
        let e = ui.add(TextEdit::singleline(pw).password(true).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0)));
        e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::PasswordInput, true, t.t("ssh.key.password")));
        let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if ui.memory(|m| m.focused().is_none()) && !enter {
            e.request_focus();
        }
        if let Some((on, words)) = keep {
            ui.add_space(2.0);
            ui::check(ui, on, words);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| (ui::primary(ui, t.t("ssh.next"), !pw.is_empty()).clicked() || enter && !pw.is_empty(), ui::button(ui, t.t("ssh.cancel"), true).clicked())).inner
    });
    if m.inner.0 { Some(true) } else { (m.inner.1 || m.should_close()).then_some(false) }
}

/// `user@server:port` typed by hand.
pub(super) fn quick(q: &str) -> Option<Host> {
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
pub(super) fn meant(q: &str, hosts: &[Host]) -> Option<Host> {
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

    #[test]
    fn files_that_are_keys() {
        let d = std::env::temp_dir().join(format!("dh-key-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("k"), "-----BEGIN").unwrap();
        std::fs::write(d.join("photo"), [0xFF, 0xD8, 0xFF]).unwrap();
        std::fs::write(d.join("big"), vec![b'a'; 200_000]).unwrap();
        assert_eq!(key_file(&d.join("k")).unwrap(), "-----BEGIN");
        assert!(key_file(&d.join("photo")).is_err() && key_file(&d.join("big")).is_err() && key_file(&d.join("none")).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
}
