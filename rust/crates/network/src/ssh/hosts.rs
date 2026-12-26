//! The saved servers, and the first visit, when there is none.
use super::conn::{Serial, Status};
use super::files::Files;
use super::forms::{Form, meant, quick};
use super::look;
use super::page::{Is, Part, Ssh, state};
use super::vault::{Host, Vault, putty, ssh_config};
use crate::bits::{self, item};
use crate::{lock, say};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui;
use eframe::egui::{self, Key, Rect, RichText, Sense, Ui, UiBuilder, pos2, vec2};

/// Is it there, in a few words for the corner of the card.
fn words(t: &I18n, is: Is) -> (Option<egui::Color32>, String) {
    match is {
        Is::Connected => (Some(P.ok), t.tx("conectado", "connected").into()),
        Is::Connecting => (Some(P.warn), t.tx("conectando", "connecting").into()),
        Is::There(ms) => (Some(P.ok), format!("{}, {ms} ms", t.tx("no ar", "up"))),
        Is::Silent => (None, t.tx("sem resposta", "no answer").into()),
        Is::Unknown => (None, String::new()),
    }
}

impl Ssh {
    /// Everything that is saved: servers first.
    pub(super) fn saved(&mut self, ui: &mut Ui, t: &I18n) {
        let v = self.env().vault();
        let first = v.hosts.is_empty();
        let (mut part, mut form) = (self.part, None);
        ui::head(ui, t, |ui| {
            // the first added is the last on the right
            match part {
                Part::Hosts if first => {}
                Part::Hosts => {
                    if ui::go(ui, "Plus", t.tx("Adicionar servidor", "Add server"), true).clicked() {
                        form = Some(Form::host(self.new_host(&v)));
                    }
                }
                Part::Keys => {
                    if ui::go(ui, "Plus", t.t("ssh.key.new"), true).clicked() {
                        form = Some(Form::Key(Default::default(), String::new(), String::new()));
                    }
                    if ui::act(ui, "KeyRound", t.t("ssh.key.generate"), !self.newkey.running()).clicked() {
                        form = Some(Form::NewKey { label: String::new(), rsa: false, pass: String::new() });
                    }
                    if self.newkey.running() {
                        ui::spinner(ui);
                    }
                }
                Part::Snippets => {
                    if ui::go(ui, "Plus", t.t("ssh.snip.new"), true).clicked() {
                        form = Some(Form::Snippet(Default::default()));
                    }
                    if ui::act(ui, "FolderPlus", t.t("ssh.snip.newPackage"), true).clicked() {
                        form = Some(Form::Name(true, String::new(), String::new()));
                    }
                }
                Part::Tunnels => {
                    let r = ui::go(ui, "Plus", t.t("ssh.tun.new"), !first);
                    if r.clicked() {
                        form = Some(Form::Tunnel(super::vault::Tunnel { host_id: v.hosts[0].id.clone(), ..Default::default() }));
                    }
                    r.on_disabled_hover_text(t.tx("Adicione um servidor antes de criar túneis.", "Add a server before creating tunnels."));
                }
                Part::Known => {
                    if ui::act(ui, "FolderOpen", t.t("ssh.logs.folder"), true).clicked() {
                        dh_core::sys::open_folder(&self.env().logs);
                    }
                }
                Part::Look => {}
            }
            if part == Part::Hosts {
                bits::dots(ui, t.tx("Mais", "More"), |ui| {
                    if !first && item(ui, "FolderPlus", t.t("ssh.group.new")) {
                        form = Some(Form::Name(false, String::new(), String::new()));
                    }
                    if item(ui, "Usb", t.tx("Conexão serial (COM)", "Serial connection (COM)")) && !self.ports.running() {
                        self.ports.start(ui.ctx(), Serial::ports);
                    }
                    if item(ui, "Download", t.tx("Importar do OpenSSH", "Import from OpenSSH")) {
                        self.import(ui.ctx(), "OpenSSH");
                    }
                    if item(ui, "Download", t.tx("Importar do PuTTY", "Import from PuTTY")) {
                        self.import(ui.ctx(), "PuTTY");
                    }
                });
            }
        });
        if let Some(f) = form {
            self.open_form(f);
        }
        if self.form.is_none() {
            bits::said(ui, t, &mut self.msg);
        }
        if let Some(e) = &self.env().store.locked {
            ui::notice(ui, P.bad, e.of(t));
        }
        if self.other {
            self.electron(ui, t);
        }
        ui::side(ui, &mut part, &[
            (Part::Hosts, "Server", t.tx("Servidores", "Servers")),
            (Part::Keys, "KeyRound", t.t("ssh.nav.keychain")),
            (Part::Snippets, "Code", t.tx("Comandos", "Commands")),
            (Part::Tunnels, "Route", t.t("ssh.nav.tunnels")),
            (Part::Known, "History", t.tx("Histórico", "History")),
            (Part::Look, "Terminal", "Terminal"),
        ], |ui, now| match now {
            Part::Hosts if first => self.first(ui, t),
            Part::Hosts => self.hosts(ui, t, &v),
            Part::Keys => self.keys(ui, t, &v),
            Part::Snippets => self.snippets(ui, t, &v),
            Part::Tunnels => self.tunnel_list(ui, t, &v),
            Part::Known => self.known(ui, t, &v),
            Part::Look => self.look(ui, t, &v),
        });
        if part != self.part {
            self.part = part;
            self.search.clear();
        }
    }

    /// The vault of the other edition, offered in one line.
    fn electron(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, "Archive", 17.0, ui::here(&ctx).tint);
                ui::at_right(ui, |ui| {
                    if ui::act(ui, "Download", t.tx("Juntar a este", "Add it to this one"), !self.bring.running()).clicked() {
                        let (s, old) = (self.env().store.clone(), self.electron.clone());
                        self.bring.start(&ctx, move || super::page::bring(&s, &old));
                    }
                    ui::tip(ui, t.tx("Copia servidores, chaves, comandos e túneis para cá. O que já está aqui fica, e o cofre de lá não é alterado.", "Copies servers, keys, commands and tunnels here. What is already here stays, and the other vault is not changed."));
                });
                ui.add(egui::Label::new(t.tx("A edição Electron também tem servidores salvos neste PC.", "The Electron edition also has servers saved on this PC.")).truncate());
            });
        });
        ui.add_space(6.0);
    }

    pub(super) fn new_host(&self, v: &Vault) -> Host {
        Host { theme_id: v.settings.terminal.default_theme_id.clone(), log_session: v.settings.terminal.log_by_default, ..Default::default() }
    }
    /// What another program saved, shown before anything is added.
    pub(super) fn import(&mut self, ctx: &egui::Context, from: &'static str) {
        if !self.config.running() {
            self.config.start(ctx, move || Ok((from, if from == "PuTTY" { putty() } else { ssh_config()? })));
        }
    }
    /// The files of a server without going through its terminal.
    fn files_of(&mut self, h: &Host, ctx: &egui::Context) {
        // the connection of an open terminal is used again
        let link = self.sessions().filter(|p| p.s.host.as_ref().is_some_and(|x| x.id == h.id)).find_map(|p| lock(&p.s.link).clone());
        let f = Files::new(self.env().clone(), h.clone(), link, ctx);
        self.files_tab(f);
    }

    /// Nothing saved yet: one thing to do, and where else servers can come from.
    fn first(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let tint = ui::here(&ctx).tint;
        let small = ui.available_width() < 720.0;
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 262.0), Sense::hover());
        ui::surface(ui, r, &resp, tint, false);
        let wide = if small { 210.0 } else { 300.0 };
        bits::eclipse(&ui.new_child(UiBuilder::new().max_rect(r)), pos2(r.left() + wide / 2.0 + 6.0, r.center().y), if small { 56.0 } else { 68.0 }, "Server", tint);
        let inside = Rect::from_min_max(pos2(r.left() + wide + 12.0, r.top() + 46.0), r.max - vec2(24.0, 20.0));
        let mut ui2 = ui.new_child(UiBuilder::new().id_salt("first").max_rect(inside));
        let u = &mut ui2;
        u.label(RichText::new(t.tx("Conecte ao seu primeiro servidor", "Connect to your first server")).font(theme::display(21.0)).color(P.strong));
        u.add(egui::Label::new(RichText::new(t.tx("Terminal e arquivos em um só lugar. O que você salvar fica criptografado neste PC.", "Terminal and files in one place. What you save stays encrypted on this PC.")).color(P.muted)).wrap());
        u.add_space(12.0);
        if ui::go(u, "Plus", t.tx("Adicionar servidor", "Add server"), true).clicked() {
            let h = self.new_host(&self.env().vault());
            self.open_form(Form::host(h));
        }
        u.add_space(10.0);
        u.horizontal(|ui| {
            let w = (ui.available_width() - 96.0).clamp(120.0, 260.0);
            let e = crate::hinted(ui, egui::TextEdit::singleline(&mut self.search).desired_width(w), t.tx("ou só conecte: usuario@servidor", "or just connect: user@server"));
            let h = quick(&self.search);
            let go = ui::act(ui, "ArrowRight", t.t("ssh.connect"), h.is_some()).on_disabled_hover_text(t.tx("Escreva o endereço do servidor.", "Type the address of the server."));
            if (go.clicked() || e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                && let Some(h) = h
            {
                self.search.clear();
                self.connect(h, None);
            }
        });
        ui.add_space(4.0);

        let (openssh, plink) = self.found;
        let n = |n: usize| t.tx("{n} servidores encontrados neste PC", "{n} servers found on this PC").replace("{n}", &n.to_string());
        let mut all: Vec<(&str, &'static str, String, String)> = vec![];
        if openssh > 0 {
            all.push(("OpenSSH", "Download", t.tx("Importar do OpenSSH", "Import from OpenSSH").into(), n(openssh)));
        }
        if plink > 0 {
            all.push(("PuTTY", "Download", t.tx("Importar do PuTTY", "Import from PuTTY").into(), n(plink)));
        }
        all.push(("COM", "Usb", t.tx("Conexão serial", "Serial connection").into(), t.tx("Roteadores, Arduino, ESP32 e placas na porta COM", "Routers, Arduino, ESP32 and boards on a COM port").into()));
        let mut go = None;
        ui::grid(ui, 280.0, all.len(), |ui, i| {
            let (id, icon, name, line) = &all[i];
            if ui::tile(ui, icon, tint, name, line, None).clicked() {
                go = Some(*id);
            }
        });
        match go {
            Some("COM") if !self.ports.running() => self.ports.start(&ctx, Serial::ports),
            Some("PuTTY") => self.import(&ctx, "PuTTY"),
            Some("OpenSSH") => self.import(&ctx, "OpenSSH"),
            _ => {}
        }
    }

    fn hosts(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        let ctx = ui.ctx().clone();
        let wake = self.env().wake.clone();
        self.looks.ask(&v.hosts, &wake);
        let open: Vec<(String, Status)> = self.sessions().filter_map(|p| Some((p.s.host.as_ref()?.id.clone(), p.s.status()))).collect();
        let field = ui::search(ui, &mut self.search, t.tx("Buscar, ou conectar a usuario@servidor:porta", "Search, or connect to user@server:port"), ui.available_width().min(460.0));
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let q = self.search.trim().to_lowercase();
        let hit = |h: &&Host| q.is_empty() || h.label.to_lowercase().contains(&q) || h.hostname.to_lowercase().contains(&q) || h.tags.iter().any(|t| t.to_lowercase().contains(&q));
        ui.add_space(6.0);
        let mut act = None;
        // an address that is not saved can be used at once
        let typed = quick(&self.search).filter(|h| q.contains(['@', '.', ':']) && !v.hosts.iter().any(|x| x.hostname.eq_ignore_ascii_case(&h.hostname) && x.port == h.port && x.username == h.username));
        if let Some(h) = &typed {
            ui::grid(ui, 300.0, 1, |ui, _| {
                bits::card(ui, 100.0, &format!("{}@{}:{}", h.username, h.hostname, h.port), true, |ui, hot| {
                    bits::title(ui, "ArrowRight", ui::here(ui.ctx()).tint, hot, &h.hostname, &format!("{}@{}:{}", h.username, h.hostname, h.port), true, 0.0);
                    ui.horizontal(|ui| {
                        ui.add_space(52.0);
                        if ui::act(ui, "Terminal", t.tx("Conectar sem salvar", "Connect without saving"), true).clicked() {
                            act = Some((h.clone(), Do::Connect));
                        }
                        if ui::act(ui, "Plus", t.tx("Salvar", "Save"), true).clicked() {
                            act = Some((h.clone(), Do::Edit));
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }
        if enter && !q.is_empty() {
            match meant(&self.search, &v.hosts) {
                Some(h) => act = Some((h, Do::Connect)),
                None => self.msg = Some(Err(say!("Mais de um servidor combina com isso. Escolha abaixo.", "More than one server matches that. Choose below."))),
            }
        }
        let mut any = typed.is_some();
        let (mut form, mut gone) = (None, None);
        let groups = v.groups.iter().map(|g| (g.id.as_str(), g.name.as_str())).chain([("", if v.groups.is_empty() { "" } else { t.t("ssh.host.noGroup") })]);
        for (gid, name) in groups {
            let list: Vec<&Host> = v.hosts.iter().filter(|h| if gid.is_empty() { !v.groups.iter().any(|g| g.id == h.group_id) } else { h.group_id == gid }).filter(hit).collect();
            if list.is_empty() && (gid.is_empty() || !q.is_empty()) {
                continue;
            }
            any |= !list.is_empty();
            if !name.is_empty() {
                ui.push_id(gid, |ui| ui.horizontal(|ui| {
                    ui::section(ui, name);
                    ui.label(RichText::new(list.len().to_string()).color(P.muted));
                    if !gid.is_empty() {
                        bits::dots(ui, &t.tx("Opções do grupo {n}", "Options of the group {n}").replace("{n}", name), |ui| {
                            if item(ui, "Edit3", t.tx("Renomear", "Rename")) {
                                form = Some(Form::Name(false, name.into(), gid.into()));
                            }
                            if item(ui, "Trash2", t.tx("Apagar grupo", "Delete group")) {
                                gone = Some((gid.to_string(), name.to_string()));
                            }
                        });
                    }
                }));
            }
            if list.is_empty() {
                ui::help(ui, t.tx("Nenhum servidor neste grupo. Escolha o grupo ao editar um servidor.", "No server in this group. Choose the group when editing a server."));
            }
            ui.push_id(("hosts", gid), |ui| ui::grid(ui, 300.0, list.len(), |ui, i| {
                let h = list[i];
                let is = state(h, &open, self.looks.get(h));
                if let Some(d) = host_card(ui, t, v, h, is) {
                    act = Some((h.clone(), d));
                }
            }));
            ui.add_space(6.0);
        }
        if !any {
            ui::empty(ui, "Search", t.tx("Nenhum servidor com esse nome", "No server with that name"), t.tx("Escreva um endereço, como usuario@servidor, para conectar direto.", "Type an address, like user@server, to connect right away."), |_| {});
        }
        if let Some(f) = form {
            self.open_form(f);
        }
        if let Some((id, n)) = gone {
            self.ask(t.tx("Apagar o grupo \"{n}\"? Os servidores continuam salvos, sem grupo.", "Delete the group \"{n}\"? Its servers stay saved, without a group.").replace("{n}", &n), "", t.t("ssh.delete"), move |me| me.change(move |v| { v.drop_group(&id); Ok(()) }, |_, _| {}));
        }
        let Some((h, d)) = act else { return };
        match d {
            Do::Connect => {
                self.search.clear();
                self.connect(h, None);
            }
            Do::Files => self.files_of(&h, &ctx),
            Do::Edit => self.open_form(Form::host(h)),
            Do::Copy => {
                let e = h.hostname.clone();
                ctx.copy_text(e);
                self.msg = Some(Ok(say!("Endereço copiado.", "Address copied.")));
            }
            Do::Twin => {
                let n = Host { id: super::vault::new_id(), label: t.tx("{n} (cópia)", "{n} (copy)").replace("{n}", &h.label), last_connected_at: String::new(), ..h };
                self.open_form(Form::host(n));
            }
            Do::Delete => {
                let through: Vec<&str> = v.hosts.iter().filter(|x| x.jump_host_id == h.id).map(|x| x.label.as_str()).collect();
                let tunnels = v.tunnels.iter().filter(|x| x.host_id == h.id).count();
                let mut text = String::new();
                if !through.is_empty() {
                    text += &t.tx("Estes servidores passam por ele e vão passar a conectar direto: {l}.", "These servers go through it and will connect directly from now on: {l}.").replace("{l}", &through.join(", "));
                }
                if tunnels > 0 {
                    text += &format!("{}{}", if text.is_empty() { "" } else { "\n" }, t.tx("Os túneis que usam este servidor também são apagados: {n}.", "The tunnels that use this server are deleted too: {n}.").replace("{n}", &tunnels.to_string()));
                }
                self.ask(t.tx("Apagar o servidor \"{n}\"? Os túneis dele também são apagados.", "Delete the server \"{n}\"? Its tunnels are deleted too.").replace("{n}", &h.label), &text, t.t("ssh.delete"), move |me| {
                    let its: Vec<String> = me.env().vault().tunnels.iter().filter(|t| t.host_id == h.id).map(|t| t.id.clone()).collect();
                    me.change(move |v| { v.drop_host(&h.id); Ok(()) }, move |me, ok| if ok { its.iter().for_each(|t| _ = me.tunnels.remove(t)) });
                });
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Do {
    Connect,
    Files,
    Edit,
    Twin,
    Copy,
    Delete,
}

fn menu(ui: &mut Ui, t: &I18n) -> Option<Do> {
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut d = None;
    for (what, icon, name) in [
        (Do::Connect, "Terminal", t.t("ssh.connect")),
        (Do::Files, "Folder", t.tx("Abrir arquivos", "Open files")),
        (Do::Edit, "Edit3", t.t("ssh.edit")),
        (Do::Twin, "Layers", t.tx("Duplicar", "Duplicate")),
        (Do::Copy, "Copy", t.tx("Copiar endereço", "Copy address")),
        (Do::Delete, "Trash2", t.t("ssh.delete")),
    ] {
        if item(ui, icon, name) {
            d = Some(what);
        }
    }
    d
}

fn host_card(ui: &mut Ui, t: &I18n, v: &Vault, h: &Host, is: Is) -> Option<Do> {
    let mut d = None;
    let (color, word) = words(t, is);
    let address = format!("{}@{}{}", h.username, h.hostname, if h.port == 22 { String::new() } else { format!(":{}", h.port) });
    let os = look::os_name(&h.os_icon, t);
    let name = [h.label.as_str(), &address, os, &word].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(". ");
    let resp = bits::card(ui, 122.0, &name, false, |ui, hot| {
        let r = ui.max_rect();
        let tint = ui::here(ui.ctx()).tint;
        let g = ui::text_in(ui, &word, egui::FontId::proportional(11.5), P.muted, 160.0, 1);
        bits::title(ui, look::os_icon(&h.os_icon), tint, hot, &h.label, &address, true, if word.is_empty() { 0.0 } else { g.size().x + 26.0 });
        if !word.is_empty() {
            bits::light(ui, pos2(r.right(), r.top() + 13.0), color, &word);
        }
        // what else there is to know, in one quiet line
        let mut more: Vec<String> = vec![];
        if let Some(j) = v.host(&h.jump_host_id) {
            more.push(format!("{} {}", t.t("ssh.host.via"), j.label));
        }
        more.extend(h.tags.iter().cloned());
        let last = bits::ago(t, &h.last_connected_at);
        if more.is_empty() && !os.is_empty() {
            more.push(os.into());
        }
        let left = r.left() + 58.0;
        let y = r.top() + 50.0;
        let b = ui::text_in(ui, &last, egui::FontId::proportional(11.5), P.muted, 110.0, 1);
        let a = ui::text_in(ui, &more.join("  ·  "), egui::FontId::proportional(11.5), P.muted, r.right() - left - b.size().x - 10.0, 1);
        ui.painter().galley(pos2(left, y), a, P.muted);
        ui.painter().galley(pos2(r.right() - b.size().x, y), b, P.muted);
        let line = Rect::from_min_max(pos2(r.left(), r.bottom() - 28.0), r.max);
        let mut ui = ui.new_child(UiBuilder::new().id_salt("do").max_rect(line).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let ui = &mut ui;
        ui.spacing_mut().item_spacing.x = 6.0;
        if ui::small(ui, (ui::icon_image("Terminal", 13.0, P.text), t.t("ssh.connect"))).clicked() {
            d = Some(Do::Connect);
        }
        if ui::small(ui, (ui::icon_image("Folder", 13.0, P.text), t.tx("Arquivos", "Files"))).clicked() {
            d = Some(Do::Files);
        }
        ui::at_right(ui, |ui| {
            if let Some(m) = bits::dots(ui, &t.tx("Mais opções de {n}", "More options of {n}").replace("{n}", &h.label), |ui| menu(ui, t)) {
                d = m.or(d);
            }
        });
    });
    if bits::opened(&resp) {
        d = Some(Do::Connect);
    }
    if resp.has_focus() {
        let (edit, delete) = ui.input(|i| (i.key_pressed(Key::F2), i.key_pressed(Key::Delete)));
        d = if edit { Some(Do::Edit) } else if delete { Some(Do::Delete) } else { d };
    }
    if let Some(m) = bits::context(&resp, |ui| menu(ui, t)) {
        d = m.or(d);
    }
    d
}

