//! The terminal tab: one thin line of tools, up to four sessions side by side, and the box to write commands in.
use super::conn::{Session, Status};
use super::files::Files;
use super::forms::Form;
use super::page::{Pane, Part, Ssh, Tab, Term};
use super::term;
use super::vault::TermSettings;
use crate::bits::{self, toggle};
use crate::lock;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{motion, ui};
use eframe::egui::{self, Align, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2};

/// What a pane that is not working offers.
#[derive(Clone, Copy, PartialEq)]
enum Do {
    Again,
    Edit,
    Gone,
}

/// The arrows in the command box: 1 to an older command, -1 to a newer one, and below the newest what was being written.
fn recall(past: &[String], at: &mut Option<usize>, line: &mut String, draft: &mut String, step: i32) {
    let next = match (*at, step) {
        (None, 1) if !past.is_empty() => {
            *draft = std::mem::take(line);
            Some(past.len() - 1)
        }
        (Some(a), 1) => Some(a.saturating_sub(1)),
        (Some(a), -1) => Some(a + 1).filter(|a| *a < past.len()),
        _ => return,
    };
    *line = next.map_or_else(|| std::mem::take(draft), |a| past[a].clone());
    *at = next;
}

impl Ssh {
    /// Sends typed bytes to the pane, or to all of them when broadcasting.
    fn type_in(x: &Term, pane: usize, b: &[u8]) {
        if b.is_empty() {
            return;
        }
        x.panes.iter().enumerate().filter(|(i, _)| x.all || *i == pane).for_each(|(_, p)| p.s.send(b));
    }
    pub(super) fn paste_in(x: &mut Term, pane: usize, text: &str) {
        let all = x.all;
        for (i, p) in x.panes.iter_mut().enumerate() {
            if all || i == pane {
                let b = lock(&p.s.s).p.screen().bracketed_paste();
                p.s.send(term::paste_bytes(text, b));
                p.v.back = 0;
            }
        }
    }

    pub(super) fn terminal(&mut self, ui: &mut Ui, t: &I18n, i: usize) {
        let ctx = ui.ctx().clone();
        let v = self.env().vault();
        let set = self.looks_now(&ctx, &v);
        let saved = self.draft.as_ref().map_or_else(|| v.settings.terminal.clone(), |d| d.0.clone());
        let tint = ui::here(&ctx).tint;
        let Tab::Term(x) = &mut self.tabs[i] else { return };
        x.focus = x.focus.min(x.panes.len() - 1);
        let (mut form, mut set_new, mut files, mut look) = (None, None, None, false);
        let mut act: Option<(usize, Do)> = None;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_height(38.0); // the texts are only painted: they take no room by themselves
            let p = &x.panes[x.focus];
            let status = p.s.status();
            ui::at_right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if x.panes.len() > 1 && ui::icon_button(ui, "X", t.t("ssh.term.closePane")).clicked() {
                    act = Some((x.focus, Do::Gone));
                }
                look = ui::icon_button(ui, "SlidersHorizontal", t.t("ssh.set.title")).clicked();
                if ui::icon_button(ui, "Search", &format!("{} ({})", t.t("ssh.menu.find"), if set.key_mode == "simple" { "Ctrl+F" } else { "Ctrl+Shift+F" })).clicked() {
                    let at = x.focus;
                    x.panes[at].v.find.get_or_insert_default();
                }
                if toggle(ui, set.command_box, "Edit3", t.t("ssh.set.commandBox")).clicked() {
                    set_new = Some(TermSettings { command_box: !set.command_box, ..saved.clone() });
                }
                if toggle(ui, x.snippets, "Code", t.t("ssh.nav.snippets")).clicked() {
                    x.snippets = !x.snippets;
                }
                if x.panes.len() > 1 && toggle(ui, x.all, "Radio", &format!("{} (Ctrl+Shift+B)", t.t("ssh.term.broadcastHelp"))).clicked() {
                    x.all = !x.all;
                }
                if x.panes.len() < 4 {
                    if ui::icon_button(ui, "LayoutTemplate", t.t("ssh.term.splitV")).clicked() {
                        form = Some(Form::Quick(String::new(), Some(true), None));
                    }
                    if ui::icon_button(ui, "PanelLeft", &format!("{} (Ctrl+Shift+D)", t.t("ssh.term.splitH"))).clicked() {
                        form = Some(Form::Quick(String::new(), Some(false), None));
                    }
                }
                let p = &x.panes[x.focus];
                if p.s.serial.is_some() && status == Status::Open && ui::small(ui, (ui::icon_image("Zap", 13.0, P.text), "BREAK")).on_hover_text(t.t("ssh.serial.break")).clicked() {
                    p.s.send_break();
                }
                let link = lock(&p.s.link).clone();
                if let (Some(l), Some(h)) = (link, &p.s.host)
                    && ui::small(ui, (ui::icon_image("Folder", 13.0, P.text), t.tx("Arquivos", "Files"))).on_hover_text(t.t("ssh.term.openSftp")).clicked()
                {
                    files = Some((h.clone(), l));
                }
                if let Some(l) = &lock(&p.s.s).log {
                    ui::badge(ui, t.t("ssh.term.logOn"), P.muted).on_hover_text(l.display().to_string());
                }
            });
            // who is at the other side, as the server itself says it
            let p = &x.panes[x.focus];
            let said = lock(&p.s.s).p.callbacks().title.clone();
            let line = match &p.s.host {
                Some(h) if said.is_empty() => format!("{}@{}", h.username, h.hostname),
                _ => said,
            };
            let w = ui.available_width() - 8.0;
            let a = ui::text_in(ui, &p.s.title, theme::semibold(14.0), P.strong, w, 1);
            let b = ui::text_in(ui, &line, theme::mono(11.5), P.muted, (w - a.size().x - 34.0).max(0.0), 1);
            let r = ui.available_rect_before_wrap();
            let c = match status { Status::Open => P.ok, Status::Connecting => P.warn, Status::Closed(None) => P.faint, Status::Closed(_) => P.bad };
            ui.painter().circle_filled(pos2(r.left() + 6.0, r.center().y), 4.0, c);
            let x0 = r.left() + 18.0;
            let wide = a.size().x;
            ui.painter().galley(pos2(x0, r.center().y - a.size().y / 2.0), a, P.strong);
            if w - wide - 34.0 > 40.0 && line != p.s.title {
                ui.painter().galley(pos2(x0 + wide + 12.0, r.center().y - b.size().y / 2.0 + 1.0), b, P.muted);
            }
        });
        let (split, cast) = ctx.input_mut(|i| (i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::D), i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::B)));
        if split && x.panes.len() < 4 {
            form = Some(Form::Quick(String::new(), Some(false), None));
        }
        if cast && x.panes.len() > 1 {
            x.all = !x.all;
        }
        x.all &= x.panes.len() > 1;
        if x.all {
            ui::notice(ui, P.warn, &t.t("ssh.term.broadcastBanner").replace("{n}", &x.panes.len().to_string()));
        }
        if !saved.hint_seen {
            ui.add_space(4.0);
            egui::Frame::new().fill(P.card).stroke(Stroke::new(1.0, P.line)).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 7)).show(ui, |ui| {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::right_to_left(Align::Center), |ui| {
                    if ui::small(ui, t.t("ssh.hint.keep")).clicked() {
                        set_new = Some(TermSettings { hint_seen: true, ..saved.clone() });
                    }
                    if ui::small(ui, t.t("ssh.hint.use")).clicked() {
                        set_new = Some(TermSettings { key_mode: "simple".into(), command_box: true, hint_seen: true, ..saved.clone() });
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui::icon(ui, "Lightbulb", 16.0, tint);
                        ui.add(egui::Label::new(RichText::new(t.tx("Quer Ctrl+C e Ctrl+V como no resto do Windows, e uma caixa para escrever os comandos?", "Do you want Ctrl+C and Ctrl+V as in the rest of Windows, and a box to write the commands in?")).color(P.soft)).wrap());
                    });
                });
            });
            ui.add_space(4.0);
        }
        if x.snippets {
            let mut run = None;
            ui.horizontal_wrapped(|ui| {
                if v.snippets.is_empty() {
                    ui::help(ui, t.t("ssh.snip.none"));
                }
                for s in &v.snippets {
                    if ui::small(ui, (ui::icon_image("PlayFill", 10.0, P.soft), s.name.as_str())).on_hover_text(RichText::new(&s.body).font(theme::mono(11.5))).clicked() {
                        run = Some(s.clone());
                    }
                }
                if ui::small(ui, (ui::icon_image("Plus", 12.0, P.soft), t.t("ssh.snip.new"))).clicked() {
                    form = Some(Form::Snippet(Default::default()));
                }
            });
            if let Some(s) = run {
                let to: Vec<u64> = x.panes.iter().enumerate().filter(|(i, _)| x.all || *i == x.focus).map(|(_, p)| p.id).collect();
                let values = s.args_schema.iter().map(|a| (a.name.clone(), a.default.clone())).collect();
                form = Some(Form::Run(s, values, to));
            }
        }

        // the page scrolls, so the terminal takes what is visible
        let rows = x.line.lines().count().max(1 + usize::from(x.line.ends_with('\n'))).min(5);
        let box_h = if set.command_box { 26.0 + 18.0 * rows as f32 } else { 0.0 };
        let space = vec2(ui.available_width(), (ui.clip_rect().bottom() - ui.cursor().top() - 26.0 - box_h).max(240.0));
        let n = x.panes.len() as f32;
        const GAP: f32 = 6.0;
        let size = if x.stacked { vec2(space.x, (space.y - GAP * (n - 1.0)) / n) } else { vec2((space.x - GAP * (n - 1.0)) / n, space.y) };
        let origin = ui.cursor().min;
        ui.allocate_space(space);
        let asked = ctx.memory(|m| m.top_modal_layer().is_some());
        let free = !ctx.any_popup_open() && !asked;
        for k in 0..x.panes.len() {
            let step = if x.stacked { vec2(0.0, (size.y + GAP) * k as f32) } else { vec2((size.x + GAP) * k as f32, 0.0) };
            let mut rect = Rect::from_min_size(origin + step, size);
            if x.panes.len() > 1 {
                let bar = Rect::from_min_size(rect.min, vec2(rect.width(), 26.0));
                rect.min.y += 27.0;
                match pane_bar(ui, t, &x.panes[k], bar, x.focus == k) {
                    Some(Do::Gone) => act = Some((k, Do::Gone)),
                    Some(_) => {
                        x.focus = k;
                        let id = x.panes[k].id;
                        ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("ssh-pane", id))));
                    }
                    None => {}
                }
            }
            let p = &mut x.panes[k];
            let id = egui::Id::unique(("ssh-pane", p.id));
            let (r, did) = ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| term::show(ui, t, &p.s, &mut p.v, &set, rect.size(), id, set.bell)).inner;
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
            if let Some(d) = over(ui, t, &x.panes[k], rect) {
                act = Some((k, d));
            }
            // Enter in a session that ended starts it again, as in PuTTY
            if did.input.contains(&b'\r') && matches!(x.panes[k].s.status(), Status::Closed(_)) {
                act = Some((k, Do::Again));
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
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if bits::item(ui, "Copy", t.t("ssh.menu.copy")) {
                        ctx.memory_mut(|m| m.request_focus(id));
                        ctx.input_mut(|i| i.events.push(egui::Event::Copy));
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestCopy);
                    }
                    if bits::item(ui, "Clipboard", t.t("ssh.menu.paste")) {
                        ctx.memory_mut(|m| m.request_focus(id));
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    }
                    if bits::item(ui, "Search", t.t("ssh.menu.find")) {
                        x.panes[k].v.find.get_or_insert_default();
                    }
                    if bits::item(ui, "Square", t.t("ssh.menu.interrupt")) {
                        x.panes[k].s.send([3]);
                    }
                    if bits::item(ui, "Eraser", t.t("ssh.menu.clear")) {
                        lock(&x.panes[k].s.s).p.screen_mut().clear_scrollback();
                        x.panes[k].s.send([0x0c]);
                    }
                });
            }
            Self::type_in(x, k, &did.input);
        }

        if set.command_box {
            ui.add_space(2.0);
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
                let e = crate::hinted(ui, TextEdit::multiline(&mut x.line).id(id).font(theme::mono(13.0)).desired_rows(rows).desired_width(ui.available_width() - 126.0).margin(egui::Margin::symmetric(12, 8)), t.tx("Escreva o comando e aperte Enter", "Write the command and press Enter"));
                send |= ui::go(ui, "Send", t.t("ssh.auth.send"), true).on_hover_text(t.tx("Enter envia, Shift+Enter quebra a linha, as setas trazem os comandos anteriores e Tab completa no servidor.", "Enter sends, Shift+Enter breaks the line, the arrows bring the previous commands and Tab completes on the server.")).clicked();
                if free && !focused && ctx.memory(|m| m.focused().is_none()) {
                    e.request_focus();
                }
                if e.changed() {
                    x.at = None;
                }
                if e.has_focus() && x.line.is_empty() && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
                    Self::type_in(x, x.focus, &[3]);
                }
                recall(&x.past, &mut x.at, &mut x.line, &mut x.draft, step);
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
        match act {
            Some((k, Do::Again)) => {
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
            Some((k, Do::Edit)) => {
                if let Some(h) = &x.panes[k].s.host {
                    form = Some(Form::host(v.host(&h.id).cloned().unwrap_or(h.clone())));
                }
            }
            Some((k, Do::Gone)) => {
                let (id, live) = (x.panes[k].id, x.panes[k].s.live());
                if live && set.confirm_close {
                    self.ask(t.tx("Encerrar a sessão deste painel?", "End the session in this pane?").into(), "", t.t("ssh.term.closePane"), move |me| me.close_pane(id));
                } else {
                    self.close_pane(id);
                }
            }
            None => {}
        }
        if let Some((h, l)) = files {
            let f = Files::new(self.env().clone(), h, Some(l), &ctx);
            self.files_tab(f);
        }
        if let Some(n) = set_new {
            self.set_look(&ctx, n);
        }
        if look {
            self.active = 0;
            self.part = Part::Look;
        }
        if let Some(f) = form {
            self.open_form(f);
        }
    }

    fn close_pane(&mut self, id: u64) {
        if let Some((x, k)) = self.pane(id).filter(|(x, _)| x.panes.len() > 1) {
            x.panes.remove(k);
            x.focus = 0;
            x.all &= x.panes.len() > 1;
        }
    }
}

/// The name over a pane when there is more than one. A click anywhere on it gives that pane the keyboard.
fn pane_bar(ui: &mut Ui, t: &I18n, p: &Pane, r: Rect, on: bool) -> Option<Do> {
    let resp = ui.interact(r, egui::Id::unique(("ssh-pane-bar", p.id)), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, &p.s.title));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.contains_pointer() || resp.has_focus(), motion::FAST);
    let lit = motion::on(ui.ctx(), resp.id.with("on"), on, motion::BASE);
    let tint = ui::here(ui.ctx()).tint;
    ui.painter().rect_filled(r, 7.0, P.card.lerp_to_gamma(P.raised, lit.max(hot * 0.7)));
    ui.painter().hline(r.left() + 8.0..=r.left() + 8.0 + 24.0 * lit, r.bottom() - 1.0, Stroke::new(2.0, tint.gamma_multiply(lit)));
    let c = match p.s.status() { Status::Open => P.ok, Status::Connecting => P.warn, _ => P.faint };
    ui.painter().circle_filled(pos2(r.left() + 13.0, r.center().y), 3.0, c);
    let color = P.soft.lerp_to_gamma(P.strong, lit.max(hot));
    let g = ui::text_in(ui, &p.s.title, theme::medium(12.0), color, r.width() - 56.0, 1);
    ui.painter().galley(pos2(r.left() + 23.0, r.center().y - g.size().y / 2.0), g, color);
    let at = Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), vec2(20.0, 20.0));
    let x = ui.interact(at, resp.id.with("x"), Sense::click()).on_hover_text(t.t("ssh.term.closePane"));
    x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {}", t.t("ssh.term.closePane"), p.s.title)));
    let xh = x.hovered() || x.has_focus();
    if xh {
        ui.painter().rect_filled(at, 6.0, P.line_strong);
    }
    ui::icon_at(ui, "X", at.center(), 12.0, if xh { P.strong } else { P.muted });
    if x.clicked() { Some(Do::Gone) } else { resp.clicked().then_some(Do::Edit) }
}

/// What is over a pane that is connecting, that could not connect, or whose session ended.
fn over(ui: &mut Ui, t: &I18n, p: &Pane, r: Rect) -> Option<Do> {
    let status = p.s.status();
    if status == Status::Open {
        return None;
    }
    let blank = {
        let s = lock(&p.s.s);
        let s = s.p.screen();
        s.scrollback_len() == 0 && s.cursor_position() == (0, 0)
    };
    let mut d = None;
    let id = ("ssh-over", p.id);
    if blank {
        let mut u = ui.new_child(UiBuilder::new().id_salt(id).max_rect(r.shrink(20.0)).layout(Layout::top_down(Align::Center)));
        let u = &mut u;
        u.add_space((r.height() / 2.0 - 100.0).max(0.0));
        let e = match &status {
            Status::Closed(e) => e,
            _ => {
                u.add_space(30.0);
                ui::spinner(u);
                u.add_space(8.0);
                u.label(RichText::new(t.tx("Conectando a {n}", "Connecting to {n}").replace("{n}", &p.s.title)).font(theme::semibold(15.0)).color(P.strong));
                if let Some(h) = &p.s.host {
                    u.label(RichText::new(format!("{}@{}:{}", h.username, h.hostname, h.port)).font(theme::mono(11.5)).color(P.muted));
                }
                return None;
            }
        };
        ui::glyph(u, "AlertCircle", P.warn, 52.0);
        u.add_space(4.0);
        u.label(RichText::new(t.tx("Não conectou a {n}", "Could not connect to {n}").replace("{n}", &p.s.title)).font(theme::semibold(15.5)).color(P.strong));
        u.scope(|ui| {
            ui.set_max_width(480.0);
            ui.add(egui::Label::new(RichText::new(e.as_ref().map_or(t.t("ssh.term.closed"), |e| e.of(t))).color(P.muted)).wrap());
        });
        u.add_space(8.0);
        ui::middle(u, |ui| {
            if ui::go(ui, "RefreshCw", t.t("ssh.retry"), true).clicked() {
                d = Some(Do::Again);
            }
            if p.s.host.is_some() && ui::act(ui, "Edit3", t.tx("Editar servidor", "Edit server"), true).clicked() {
                d = Some(Do::Edit);
            }
        });
        return d;
    }
    let Status::Closed(e) = status else { return None };
    let bar = Rect::from_min_max(pos2(r.left() + 8.0, r.bottom() - 50.0), pos2(r.right() - 8.0, r.bottom() - 8.0));
    ui.painter().rect(bar, 9.0, P.raised, Stroke::new(1.0, P.line_strong), egui::StrokeKind::Inside);
    let mut u = ui.new_child(UiBuilder::new().id_salt(id).max_rect(bar.shrink2(vec2(12.0, 5.0))).layout(Layout::left_to_right(Align::Center)));
    ui::at_right(&mut u, |ui| {
        if ui::go(ui, "RefreshCw", t.t("ssh.term.reconnect"), true).clicked() {
            d = Some(Do::Again);
        }
    });
    ui::icon(&mut u, "Power", 15.0, if e.is_some() { P.bad } else { P.muted });
    let text = e.as_ref().map_or(t.t("ssh.term.closed"), |e| e.of(t));
    u.add(egui::Label::new(RichText::new(text).color(P.text)).truncate()).on_hover_text(text);
    d
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_arrows_bring_commands_and_give_the_line_back() {
        let past = ["ls", "top"].map(String::from);
        let (mut at, mut line, mut draft) = (None, "apt upd".to_string(), String::new());
        let mut go = |step| {
            super::recall(&past, &mut at, &mut line, &mut draft, step);
            line.clone()
        };
        assert_eq!([-1, 1, 1, 1, -1, -1, -1].map(&mut go), ["apt upd", "top", "ls", "ls", "top", "apt upd", "apt upd"]);
        super::recall(&[], &mut None, &mut line, &mut draft, 1);
        assert_eq!(line, "apt upd");
    }
}
