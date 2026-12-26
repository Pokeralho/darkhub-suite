//! The other things SSH keeps: passwords and keys, saved commands, tunnels, history, and how the terminal looks.
use super::conn::{Running, TunStatus};
use super::forms::Form;
use super::page::{FONTS, Ssh};
use super::term;
use super::vault::{Snippet, TermSettings, Tunnel, Vault};
use crate::bits::{self, item};
use crate::{lock, say};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{motion, sys, ui};
use eframe::egui::{self, Color32, Rect, RichText, Stroke, Ui, Vec2, pos2, vec2};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

impl Ssh {
    pub(super) fn keys(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        if v.credentials.is_empty() {
            return ui::empty(ui, "KeyRound", t.tx("Conecte sem digitar a senha", "Connect without typing the password"), t.tx("Guarde uma senha ou uma chave SSH e escolha-a nos seus servidores. Tudo fica criptografado pelo Windows, só para este usuário.", "Save a password or an SSH key and choose it in your servers. Everything is encrypted by Windows, only for this user."), |_| {});
        }
        ui::help(ui, t.tx("Criptografadas pelo Windows, só para este usuário.", "Encrypted by Windows, only for this user."));
        ui.add_space(4.0);
        let tint = ui::here(ui.ctx()).tint;
        let mut act = None;
        ui::grid(ui, 300.0, v.credentials.len(), |ui, i| {
            let c = &v.credentials[i];
            let used = v.hosts.iter().filter(|h| h.credential_id == c.id).count();
            let (icon, kind) = match c.kind.as_str() {
                "ssh_key" => ("KeyRound", format!("{} {}", t.tx("Chave", "Key"), short(&c.algorithm))),
                "agent" => ("Fingerprint", t.t("ssh.key.kind.agent").into()),
                _ => ("Lock", t.t("ssh.key.kind.password").into()),
            };
            let mut line = kind.trim().to_string();
            if !c.username.is_empty() {
                line += &format!(", {}", c.username);
            }
            if !c.passphrase.is_empty() {
                line += &format!(", {}", t.t("ssh.key.hasPassphrase"));
            }
            let use_line = match used {
                0 => t.tx("Nenhum servidor usa", "No server uses it").to_string(),
                1 => t.tx("1 servidor usa", "1 server uses it").to_string(),
                n => t.tx("{n} servidores usam", "{n} servers use it").replace("{n}", &n.to_string()),
            };
            let r = bits::card(ui, 112.0, &format!("{}. {line}. {use_line}", c.label), false, |ui, hot| {
                let r = ui.max_rect();
                bits::title(ui, icon, tint, hot, &c.label, &line, false, 0.0);
                let bottom = Rect::from_min_max(pos2(r.left(), r.bottom() - 28.0), r.max);
                let mut u = ui.new_child(egui::UiBuilder::new().id_salt("do").max_rect(bottom).layout(egui::Layout::left_to_right(egui::Align::Center)));
                ui::at_right(&mut u, |ui| {
                    if let Some(Some(a)) = bits::dots(ui, &t.tx("Opções de {n}", "Options of {n}").replace("{n}", &c.label), |ui| key_menu(ui, t, !c.public_key.is_empty())) {
                        act = Some((i, a));
                    }
                    if !c.public_key.is_empty() && ui::icon_button(ui, "Copy", t.t("ssh.key.copyPublic")).clicked() {
                        act = Some((i, Do::Copy));
                    }
                });
                let small = if c.fingerprint_sha256.is_empty() { (use_line.clone(), egui::FontId::proportional(11.5)) } else { (c.fingerprint_sha256.clone(), theme::mono(11.0)) };
                let g = ui::text_in(&u, &small.0, small.1, P.muted, u.available_width(), 1);
                let at = u.available_rect_before_wrap();
                u.painter().galley(pos2(at.left(), at.center().y - g.size().y / 2.0), g, P.muted);
            });
            if bits::opened(&r) {
                act = Some((i, Do::Edit));
            }
            if let Some(Some(a)) = bits::context(&r, |ui| key_menu(ui, t, !c.public_key.is_empty())) {
                act = Some((i, a));
            }
            r.on_hover_text(if c.fingerprint_sha256.is_empty() { use_line } else { format!("{use_line}\n{}", c.fingerprint_sha256) });
        });
        let Some((i, a)) = act else { return };
        let c = &v.credentials[i];
        match a {
            Do::Copy => {
                ui.ctx().copy_text(c.public_key.clone());
                self.msg = Some(Ok(say!("Chave pública copiada.", "Public key copied.")));
            }
            Do::Delete => {
                let (id, n) = (c.id.clone(), v.hosts.iter().filter(|h| h.credential_id == c.id).count());
                self.ask(t.tx("Apagar \"{n}\"? Servidores que deixam de usar esta credencial: {u}.", "Delete \"{n}\"? Servers that stop using this credential: {u}.").replace("{n}", &c.label).replace("{u}", &n.to_string()), "", t.t("ssh.delete"), move |me| me.change(move |v| { v.drop_credential(&id); Ok(()) }, |_, _| {}));
            }
            _ => self.open_form(Form::Key(c.clone(), String::new(), String::new())),
        }
    }

    pub(super) fn snippets(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        if v.snippets.is_empty() && v.snippet_packages.is_empty() {
            return ui::empty(ui, "Code", t.tx("Seus comandos a um clique", "Your commands one click away"), t.t("ssh.snip.empty"), |_| {});
        }
        ui::search(ui, &mut self.search, t.t("ssh.snip.search"), ui.available_width().min(460.0));
        ui.add_space(6.0);
        let live = self.sessions().any(|p| p.s.live());
        let q = self.search.trim().to_lowercase();
        let tint = ui::here(ui.ctx()).tint;
        let (mut act, mut pack, mut any) = (None, None, false);
        for (pid, name) in v.snippet_packages.iter().map(|p| (p.id.as_str(), p.name.as_str())).chain([("", t.t("ssh.snip.noPackage"))]) {
            let list: Vec<&Snippet> = v.snippets.iter().filter(|s| if pid.is_empty() { !v.snippet_packages.iter().any(|p| p.id == s.package_id) } else { s.package_id == pid }).filter(|s| q.is_empty() || s.name.to_lowercase().contains(&q) || s.body.to_lowercase().contains(&q)).collect();
            if list.is_empty() && (pid.is_empty() || !q.is_empty()) {
                continue;
            }
            any = true;
            if !v.snippet_packages.is_empty() {
                ui.push_id(pid, |ui| ui.horizontal(|ui| {
                    ui::section(ui, name);
                    ui.label(RichText::new(list.len().to_string()).color(P.muted));
                    if !pid.is_empty() {
                        bits::dots(ui, &t.tx("Opções do pacote {n}", "Options of the package {n}").replace("{n}", name), |ui| {
                            if item(ui, "Edit3", t.tx("Renomear", "Rename")) {
                                pack = Some((pid.to_string(), name.to_string(), false));
                            }
                            if item(ui, "Trash2", t.tx("Apagar pacote", "Delete package")) {
                                pack = Some((pid.to_string(), name.to_string(), true));
                            }
                        });
                    }
                }));
                if list.is_empty() {
                    ui::help(ui, t.t("ssh.snip.emptyPackage"));
                }
            }
            ui.push_id(("snippets", pid), |ui| ui::grid(ui, 300.0, list.len(), |ui, i| {
                let s = list[i];
                let r = bits::card(ui, 124.0, &s.name, false, |ui, hot| {
                    let r = ui.max_rect();
                    let right = Rect::from_min_size(r.min, vec2(r.width(), 26.0));
                    ui::icon_at(ui, "Code", pos2(r.left() + 8.0, right.center().y), 16.0, tint.lerp_to_gamma(P.strong, 0.3 * hot));
                    let mut u = ui.new_child(egui::UiBuilder::new().id_salt("top").max_rect(right).layout(egui::Layout::right_to_left(egui::Align::Center)));
                    u.scope(|ui| {
                        if let Some(Some(a)) = bits::dots(ui, &t.tx("Opções de {n}", "Options of {n}").replace("{n}", &s.name), |ui| snip_menu(ui, t)) {
                            act = Some((s.clone(), a));
                        }
                        if s.run_on_connect {
                            ui::badge(ui, t.t("ssh.snip.onConnectTag"), P.warn).on_hover_text(t.tx("Executar ao conectar em qualquer servidor", "Run when connecting to any server"));
                        }
                    });
                    let name = ui::text_in(ui, &s.name, theme::semibold(13.5), P.strong, u.min_rect().left() - r.left() - 32.0, 1);
                    ui.painter().galley(pos2(r.left() + 24.0, right.center().y - name.size().y / 2.0), name, P.strong);
                    // the command on a dark plate, as in the terminal
                    let code = Rect::from_min_max(pos2(r.left(), r.top() + 32.0), pos2(r.right() - 44.0, r.bottom()));
                    ui.painter().rect_filled(code, 8.0, P.bg);
                    let body = s.body.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).take(3).collect::<Vec<_>>().join("\n");
                    let g = ui::text_in(ui, &body, theme::mono(11.5), P.soft, code.width() - 20.0, 3);
                    ui.painter().with_clip_rect(code.intersect(ui.clip_rect())).galley(pos2(code.left() + 10.0, code.center().y - g.size().y / 2.0), g, P.soft);
                    let at = Rect::from_center_size(pos2(r.right() - 17.0, code.center().y), Vec2::splat(34.0));
                    if run_button(ui, at, live, &t.tx("Executar {n}", "Run {n}").replace("{n}", &s.name), t.t("ssh.snip.noLive")) {
                        act = Some((s.clone(), Do::Run));
                    }
                });
                if bits::opened(&r) {
                    act = Some((s.clone(), if live { Do::Run } else { Do::Edit }));
                }
                if let Some(Some(a)) = bits::context(&r, |ui| snip_menu(ui, t)) {
                    act = Some((s.clone(), a));
                }
            }));
            ui.add_space(6.0);
        }
        if !any {
            ui::empty(ui, "Search", t.tx("Nenhum comando com esse nome", "No command with that name"), "", |_| {});
        }
        match pack {
            Some((id, n, true)) => self.ask(t.t("ssh.snip.confirmDelete").replace("{n}", &n), t.tx("Os comandos continuam salvos, sem pacote.", "The commands stay saved, without a package."), t.t("ssh.delete"), move |me| me.change(move |v| { v.snippet_packages.retain(|p| p.id != id); Ok(()) }, |_, _| {})),
            Some((id, n, false)) => self.open_form(Form::Name(true, n, id)),
            None => {}
        }
        match act {
            Some((s, Do::Run)) => self.run_form(&s, vec![]),
            Some((s, Do::Copy)) => {
                ui.ctx().copy_text(s.body);
                self.msg = Some(Ok(say!("Comando copiado.", "Command copied.")));
            }
            Some((s, Do::Delete)) => self.ask(t.t("ssh.snip.confirmDelete").replace("{n}", &s.name), "", t.t("ssh.delete"), move |me| me.change(move |v| { v.drop_snippet(&s.id); Ok(()) }, |_, _| {})),
            Some((s, Do::Edit)) => self.open_form(Form::Snippet(s)),
            None => {}
        }
    }
    pub(super) fn run_form(&mut self, s: &Snippet, targets: Vec<u64>) {
        let values = s.args_schema.iter().map(|a| (a.name.clone(), a.default.clone())).collect();
        self.open_form(Form::Run(s.clone(), values, targets));
    }

    pub(super) fn tunnel_list(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        if v.tunnels.is_empty() {
            return ui::empty(ui, "Route", t.tx("Um serviço de lá, como se fosse aqui", "A service from there, as if it were here"), if v.hosts.is_empty() { t.tx("Adicione um servidor antes de criar túneis.", "Add a server before creating tunnels.") } else { t.t("ssh.tun.empty") }, |_| {});
        }
        ui::help(ui, t.tx("Continuam ligados com a janela fechada, enquanto o DarkHub estiver aberto.", "They stay on with the window closed, while DarkHub is running."));
        ui.add_space(4.0);
        let (mut act, mut turn) = (None, None);
        for x in &v.tunnels {
            let run = self.tunnels.get(&x.id);
            let st = run.map(|r| lock(&r.status).clone());
            let on = matches!(st, Some(TunStatus::Active | TunStatus::Starting));
            let name = if x.label.is_empty() { v.host(&x.host_id).map_or(t.t("ssh.tun.host"), |h| &h.label) } else { &x.label };
            let (line, color) = tunnel_words(t, run, st.as_ref());
            let trouble = run.filter(|_| on).and_then(|r| lock(&r.flow.last).clone());
            let tall = if trouble.is_some() || matches!(st, Some(TunStatus::Failed(_))) { 124.0 } else { 104.0 };
            let r = ui.push_id(&x.id, |ui| bits::card(ui, tall, &format!("{name}. {line}"), on, |ui, _| {
                let r = ui.max_rect();
                let top = Rect::from_min_size(r.min, vec2(r.width(), 26.0));
                let mut u = ui.new_child(egui::UiBuilder::new().id_salt("top").max_rect(top).layout(egui::Layout::left_to_right(egui::Align::Center)));
                ui::at_right(&mut u, |ui| {
                    if let Some(Some(a)) = bits::dots(ui, &t.tx("Opções de {n}", "Options of {n}").replace("{n}", name), |ui| tunnel_menu(ui, t, on)) {
                        act = Some((x.id.clone(), a));
                    }
                    let mut now = on;
                    if ui::switch(ui, &mut now, &t.tx("Ligar o túnel {n}", "Turn on the tunnel {n}").replace("{n}", name)).clicked() {
                        turn = Some((x.id.clone(), now));
                    }
                    if x.auto_start {
                        ui::badge(ui, t.tx("liga com o DarkHub", "starts with DarkHub"), P.muted);
                    }
                    let w = 190.0f32.min(ui.available_width() * 0.45);
                    let g = ui::text_in(ui, &line, egui::FontId::proportional(12.0), P.muted, w, 1);
                    let (at, _) = ui.allocate_exact_size(vec2(g.size().x + 20.0, 20.0), egui::Sense::hover());
                    bits::light(ui, pos2(at.right(), at.center().y), color, &line);
                });
                u.add(egui::Label::new(RichText::new(name).font(theme::semibold(14.0)).color(P.strong)).truncate());
                let path = Rect::from_min_size(pos2(r.left(), r.top() + 36.0), vec2(r.width(), 44.0));
                tunnel_path(ui, t, v, x, path, if on { color } else { None }, matches!(st, Some(TunStatus::Active)));
                let bad = match &st {
                    Some(TunStatus::Failed(e)) => Some((e.of(t).to_string(), P.bad)),
                    _ => trouble.map(|e| (e.of(t).to_string(), P.warn)),
                };
                if let Some((e, c)) = bad {
                    let g = ui::text_in(ui, &e, egui::FontId::proportional(12.0), c, r.width() - 22.0, 1);
                    ui::icon_at(ui, "AlertCircle", pos2(r.left() + 7.0, r.bottom() - 7.0), 14.0, c);
                    ui.painter().galley(pos2(r.left() + 20.0, r.bottom() - 7.0 - g.size().y / 2.0), g, c);
                }
            })).inner;
            if bits::opened(&r) {
                turn = Some((x.id.clone(), !on));
            }
            if let Some(Some(a)) = bits::context(&r, |ui| tunnel_menu(ui, t, on)) {
                act = Some((x.id.clone(), a));
            }
            if let Some(TunStatus::Failed(e)) = &st {
                r.on_hover_text(e.of(t));
            }
        }
        match turn {
            Some((id, true)) => self.tunnel_on(&id),
            Some((id, false)) => _ = self.tunnels.remove(&id),
            None => {}
        }
        let Some((id, a)) = act else { return };
        let Some(x) = v.tunnels.iter().find(|x| x.id == id).cloned() else { return };
        match a {
            Do::Delete => self.ask(t.t("ssh.tun.confirmDelete").replace("{n}", &x.label), "", t.t("ssh.delete"), move |me| {
                me.tunnels.remove(&id);
                me.change(move |v| { v.tunnels.retain(|t| t.id != id); Ok(()) }, |_, _| {});
            }),
            Do::Copy => {
                ui.ctx().copy_text(format!("{}:{}", x.bind_address, x.bind_port));
                self.msg = Some(Ok(say!("Endereço copiado.", "Address copied.")));
            }
            _ => self.open_form(Form::Tunnel(x)),
        }
    }

    pub(super) fn known(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        ui::section(ui, t.t("ssh.logs.title"));
        if v.session_logs.is_empty() {
            ui::help(ui, t.tx("As próximas conexões aparecem aqui.", "The next connections show up here."));
        }
        let mut open = None;
        ui.push_id("sessions", |ui| for (n, l) in v.session_logs.iter().take(100).enumerate() {
            let bad = !l.error.is_empty();
            let r = ui::row(ui, n, &format!("{} {}", l.host, bits::moment(&l.started_at)), false, 46.0, |ui| {
                ui::at_right(ui, |ui| {
                    if !l.log_file_path.is_empty() && ui::small(ui, (ui::icon_image("FileText", 13.0, P.text), t.t("ssh.logs.open"))).clicked() {
                        open = Some(l.log_file_path.clone());
                    }
                    ui.label(RichText::new(length(t, &l.started_at, &l.ended_at)).size(12.0).color(P.muted));
                });
                ui::icon(ui, if bad { "AlertCircle" } else { "Terminal" }, 16.0, if bad { P.warn } else { P.muted });
                ui::lines(ui, &l.host, &if bad { format!("{}  ·  {}", bits::moment(&l.started_at), l.error) } else { bits::moment(&l.started_at) });
            });
            if bad {
                r.on_hover_text(&l.error);
            }
        });
        if let Some(f) = open {
            sys::open_path(std::path::Path::new(&f));
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.t("ssh.kh.title"));
            ui::tip(ui, t.t("ssh.kh.help"));
        });
        if v.known_hosts.is_empty() {
            ui::help(ui, t.t("ssh.kh.empty"));
        }
        let mut gone = None;
        ui.push_id("known", |ui| for (n, k) in v.known_hosts.iter().enumerate() {
            ui::row(ui, n, &format!("{}:{}", k.hostname, k.port), false, 46.0, |ui| {
                ui::at_right(ui, |ui| {
                    if ui::small(ui, t.t("ssh.kh.revoke")).clicked() {
                        gone = Some((k.hostname.clone(), k.port));
                    }
                    if ui.available_width() > 420.0 {
                        ui.label(RichText::new(format!("{} {}", t.tx("visto", "seen"), bits::ago(t, &k.last_seen_at))).size(12.0).color(P.muted));
                    }
                });
                ui::icon(ui, "ShieldCheck", 16.0, P.muted);
                ui::lines(ui, &format!("{}:{}", k.hostname, k.port), &format!("{}  {}", k.key_type, k.fingerprint_sha256));
            }).on_hover_text(format!("{} {}\n{}", t.t("ssh.kh.trusted"), bits::moment(&k.trusted_at), k.fingerprint_sha256));
        });
        if let Some((h, p)) = gone {
            self.ask(t.t("ssh.kh.confirmRevoke").replace("{h}", &h), "", t.t("ssh.kh.revoke"), move |me| me.change(move |v| { v.known_hosts.retain(|k| !(k.hostname == h && k.port == p)); Ok(()) }, |_, _| {}));
        }
    }

    /// How the terminal looks and answers, with a sample that changes at once.
    pub(super) fn look(&mut self, ui: &mut Ui, t: &I18n, v: &Vault) {
        let shown = self.looks_now(ui.ctx(), v);
        let old = self.draft.as_ref().map_or_else(|| v.settings.terminal.clone(), |d| d.0.clone());
        let mut s = old.clone();
        term::sample(ui, &shown, vec2(ui.available_width(), 128.0));
        ui.add_space(4.0);
        ui::grid(ui, 150.0, term::THEMES.len(), |ui, i| {
            let th = &term::THEMES[i];
            if term::theme_tile(ui, th, s.default_theme_id == th.id).clicked() {
                s.default_theme_id = th.id.into();
            }
        });
        ui.add_space(6.0);
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            let simple = s.key_mode == "simple";
            ui::setting(ui, "Keyboard", t.t("ssh.set.mode"), t.t(if simple { "ssh.set.modeSimpleHelp" } else { "ssh.set.modeClassicHelp" }), |ui| {
                // from right to left
                ui::choice(ui, &mut s.key_mode, "classic".to_string(), t.t("ssh.set.modeClassic"));
                ui::choice(ui, &mut s.key_mode, "simple".to_string(), t.t("ssh.set.modeSimple"));
            });
            ui::setting(ui, "Edit3", t.t("ssh.set.commandBox"), t.tx("Escreva o comando como em um editor de texto e aperte Enter para enviar.", "Write the command as in a text editor and press Enter to send."), |ui| ui::switch(ui, &mut s.command_box, t.t("ssh.set.commandBox")));
            ui::setting(ui, "Type", t.t("ssh.set.font"), t.t("ssh.set.zoomHelp"), |ui| {
                ui.add(egui::DragValue::new(&mut s.font_size).range(8.0..=32.0).speed(0.1).fixed_decimals(0).suffix(" px")).on_hover_text(t.t("ssh.set.fontSize"));
                let own = t.tx("Padrão do DarkHub", "DarkHub's own");
                let now = if s.font.is_empty() { own.to_string() } else { s.font.clone() };
                ui::combo("font").selected_text(now).width(170.0).show_ui(ui, |ui| {
                    ui::choice(ui, &mut s.font, String::new(), own);
                    for (n, _) in FONTS.iter().filter(|f| self.here.contains(&f.0)) {
                        ui::choice(ui, &mut s.font, n.to_string(), *n);
                    }
                });
            });
            ui::setting(ui, "Minus", t.t("ssh.set.cursor"), "", |ui| {
                ui::check(ui, &mut s.cursor_blink, t.t("ssh.set.blink"));
                for (k, l) in [("underline", "ssh.set.underline"), ("bar", "ssh.set.bar"), ("block", "ssh.set.block")] {
                    ui::choice(ui, &mut s.cursor_style, k.to_string(), t.t(l));
                }
            });
            ui::fold(t.tx("Mais opções", "More options")).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                ui.add_space(4.0);
                ui::setting(ui, "ArrowDownUp", t.t("ssh.set.lineHeight"), "", |ui| ui.add(egui::DragValue::new(&mut s.line_height).range(1.0..=2.0).speed(0.01).fixed_decimals(2)));
                ui::setting(ui, "History", t.t("ssh.set.scrollback"), t.tx("Vale para as próximas sessões.", "Counts for the next sessions."), |ui| ui.add(egui::DragValue::new(&mut s.scrollback).range(500..=200_000).speed(100)));
                for (icon, title, help, on) in [
                    ("Copy", "ssh.set.copyOnSelect", "ssh.set.copyOnSelectHelp", &mut s.copy_on_select),
                    ("MousePointerClick", "ssh.set.rightClick", "", &mut s.right_click_paste),
                    ("Clipboard", "ssh.set.confirmPaste", "ssh.set.confirmPasteHelp", &mut s.confirm_paste),
                    ("LogOut", "ssh.set.confirmClose", "", &mut s.confirm_close),
                    ("Bell", "ssh.set.bell", "", &mut s.bell),
                    ("FileText", "ssh.set.logDefault", "ssh.set.logDefaultHelp", &mut s.log_by_default),
                ] {
                    ui::setting(ui, icon, t.t(title), if help.is_empty() { "" } else { t.t(help) }, |ui| ui::switch(ui, on, t.t(title)));
                }
            });
        });
        if s != old {
            self.set_look(ui.ctx(), s);
        }
    }
    /// Shown at once, written when the person stops changing it.
    pub(super) fn set_look(&mut self, ctx: &egui::Context, s: TermSettings) {
        self.draft = Some((s, Instant::now()));
        ctx.request_repaint_after(Duration::from_millis(450));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Do {
    Run,
    Copy,
    Edit,
    Delete,
}
fn chosen(ui: &mut Ui, all: &[(Do, &'static str, &str)]) -> Option<Do> {
    ui.spacing_mut().item_spacing.y = 2.0;
    all.iter().filter(|(_, icon, name)| item(ui, icon, name)).map(|x| x.0).last()
}
fn key_menu(ui: &mut Ui, t: &I18n, public: bool) -> Option<Do> {
    let all = [(Do::Copy, "Copy", t.t("ssh.key.copyPublic")), (Do::Edit, "Edit3", t.t("ssh.edit")), (Do::Delete, "Trash2", t.t("ssh.delete"))];
    chosen(ui, if public { &all } else { &all[1..] })
}
fn snip_menu(ui: &mut Ui, t: &I18n) -> Option<Do> {
    chosen(ui, &[(Do::Edit, "Edit3", t.t("ssh.edit")), (Do::Copy, "Copy", t.t("ssh.copy")), (Do::Delete, "Trash2", t.t("ssh.delete"))])
}
fn tunnel_menu(ui: &mut Ui, t: &I18n, on: bool) -> Option<Do> {
    let all = [(Do::Copy, "Copy", t.tx("Copiar endereço", "Copy address")), (Do::Edit, "Edit3", t.t("ssh.edit")), (Do::Delete, "Trash2", t.t("ssh.delete"))];
    // one that is on is changed only after it was turned off
    if on { chosen(ui, &[all[0], all[2]]) } else { chosen(ui, &all) }
}

/// `ssh-ed25519` as people say it.
fn short(algorithm: &str) -> String {
    match algorithm.trim_start_matches("ssh-") {
        "ed25519" => "Ed25519".into(),
        a if a.contains("rsa") => "RSA".into(),
        a if a.contains("ecdsa") => "ECDSA".into(),
        a => a.into(),
    }
}
/// How long a session was open.
fn length(t: &I18n, from: &str, to: &str) -> String {
    let at = |s| chrono::DateTime::parse_from_rfc3339(s).ok();
    let (Some(a), Some(b)) = (at(from), at(to)) else { return String::new() };
    match (b - a).num_seconds().max(0) {
        s @ ..60 => format!("{s} s"),
        s @ ..3600 => format!("{} min", s / 60),
        s => t.tx("{h} h {m} min", "{h} h {m} min").replace("{h}", &(s / 3600).to_string()).replace("{m}", &(s / 60 % 60).to_string()),
    }
}

/// The round button that runs a saved command.
fn run_button(ui: &mut Ui, r: Rect, enabled: bool, name: &str, why: &str) -> bool {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let resp = ui.interact(r, ui.scope_id().with("run"), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), enabled && (resp.hovered() || resp.has_focus()), motion::FAST);
    ui.painter().circle(r.center(), 15.0 + hot, P.raised.lerp_to_gamma(P.corona, 0.12 + 0.88 * hot).gamma_multiply(if enabled { 1.0 } else { 0.5 }), Stroke::new(1.0, P.line_strong));
    ui::icon_at(ui, "PlayFill", r.center() + vec2(1.0, 0.0), 13.0, if !enabled { P.faint } else { P.text.lerp_to_gamma(P.ink, hot) });
    let r = if enabled { resp.on_hover_text(name) } else { resp.on_hover_text(why) };
    r.clicked()
}

fn tunnel_words(t: &I18n, run: Option<&Running>, st: Option<&TunStatus>) -> (String, Option<Color32>) {
    match (st, run) {
        (Some(TunStatus::Starting), _) => (t.t("ssh.tun.starting").into(), Some(P.warn)),
        (Some(TunStatus::Failed(_)), _) => (t.tx("não ligou", "did not start").into(), Some(P.bad)),
        (Some(TunStatus::Active), Some(r)) => {
            let (up, down) = (r.flow.up.load(Relaxed), r.flow.down.load(Relaxed));
            let mut s = match r.flow.open.load(Relaxed) {
                0 => t.t("ssh.tun.active").to_string(),
                1 => t.tx("1 conexão", "1 connection").to_string(),
                n => t.tx("{n} conexões", "{n} connections").replace("{n}", &n.to_string()),
            };
            if up + down > 0 {
                s += &format!(", {}", t.bytes((up + down) as f64));
            }
            (s, Some(P.ok))
        }
        _ => (t.tx("desligado", "off").into(), None),
    }
}

/// Where a tunnel goes, drawn: this PC, the server and what is behind it, joined by lines that move while it is on.
pub(super) fn tunnel_path(ui: &Ui, t: &I18n, v: &Vault, x: &Tunnel, r: Rect, color: Option<Color32>, flows: bool) {
    let pc = t.tx("Este PC", "This PC");
    let host = v.host(&x.host_id).map_or("--", |h| h.label.as_str());
    let target = |empty: &str| if x.target_host.trim().is_empty() { empty.to_string() } else { format!("{}:{}", x.target_host, x.target_port) };
    let port = |a: &str| if ["127.0.0.1", "localhost", "::1", "[::1]", ""].contains(&a.trim()) { format!(":{}", x.bind_port) } else { format!("{a}:{}", x.bind_port) };
    let all: [(&'static str, String, String); 3] = match x.kind.as_str() {
        "remote" => [("Server", host.into(), port(&x.bind_address)), ("Laptop", pc.into(), String::new()), ("Target", t.tx("Destino", "Target").into(), target("..."))],
        "dynamic" => [("Laptop", pc.into(), format!("SOCKS5 {}", port(&x.bind_address))), ("Server", host.into(), String::new()), ("Globe", t.tx("Internet", "Internet").into(), t.tx("pela rede do servidor", "through the network of the server").into())],
        _ => [("Laptop", pc.into(), port(&x.bind_address)), ("Server", host.into(), String::new()), ("Target", t.tx("Destino", "Target").into(), target("..."))],
    };
    let tint = ui::here(ui.ctx()).tint;
    let (link, p) = (color.unwrap_or(P.line_strong), ui.painter());
    let gap = 34.0f32.max(r.width() * 0.07);
    let wide = (r.width() - 2.0 * gap) / 3.0;
    for (i, (icon, name, line)) in all.iter().enumerate() {
        let b = Rect::from_min_size(pos2(r.left() + i as f32 * (wide + gap), r.top()), vec2(wide, r.height()));
        p.rect(b, 9.0, P.bg.gamma_multiply(0.75), Stroke::new(1.0, P.line), egui::StrokeKind::Inside);
        ui::icon_at(ui, icon, pos2(b.left() + 20.0, b.center().y), 17.0, tint);
        let w = wide - 48.0;
        let a = ui::text_in(ui, name, theme::medium(12.5), P.text, w, 1);
        if line.is_empty() {
            p.galley(pos2(b.left() + 38.0, b.center().y - a.size().y / 2.0), a, P.text);
        } else {
            let c = ui::text_in(ui, line, theme::mono(11.0), P.muted, w, 1);
            let top = b.center().y - (a.size().y + 1.0 + c.size().y) / 2.0;
            let h = a.size().y;
            p.galley(pos2(b.left() + 38.0, top), a, P.text);
            p.galley(pos2(b.left() + 38.0, top + h + 1.0), c, P.muted);
        }
        if i > 0 {
            let (from, to) = (b.left() - gap + 4.0, b.left() - 4.0);
            let y = b.center().y;
            p.hline(from..=to, y, Stroke::new(1.5, link));
            p.add(egui::Shape::line(vec![pos2(to - 5.0, y - 4.0), pos2(to, y), pos2(to - 5.0, y + 4.0)], Stroke::new(1.5, link)));
            if flows && motion::flows(ui.ctx()) {
                let s = ui.input(|i| i.time) as f32;
                let k = (s * 0.7 + i as f32 * 0.5).fract();
                p.circle_filled(pos2(from + (to - from) * k, y), 2.6, link.lerp_to_gamma(Color32::WHITE, 0.3));
                ui.ctx().request_repaint_after(Duration::from_millis(33));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn words_of_keys_and_sessions() {
        assert_eq!([short("ssh-ed25519"), short("rsa-sha2-512"), short("ecdsa-sha2-nistp256"), short("")], ["Ed25519", "RSA", "ECDSA", ""]);
        let t = I18n::new(Lang::Pt);
        assert_eq!(length(&t, "2026-12-01T10:00:00Z", "2026-12-01T10:00:42Z"), "42 s");
        assert_eq!(length(&t, "2026-12-01T10:00:00Z", "2026-12-01T12:05:00Z"), "2 h 5 min");
        assert_eq!(length(&t, "2026-12-01T10:00:00Z", ""), "", "still open or not known");
    }
}
