//! The USB ports of the PC as they are, what is in each one, and what may be switched off.
use crate::startup_page::day;
use crate::usb::{self, Change, Drive, Fail, Kind, Port, REVERT, Rule, State};
use crate::usb_hub::{self, Socket, Speed};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, motion};
use eframe::egui::{self, Align, Color32, FontId, Id, Layout, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Default, Clone, Copy, Debug, PartialEq)]
enum Tab {
    #[default]
    Ports,
    Rules,
    Seen,
    Changes,
}
/// What the person asked for, one after the other.
#[derive(Clone)]
enum Act {
    Rule(Rule, bool),
    Device(Port, bool),
    Eject(Drive),
    Undo(Change),
    /// The keyboard or mouse stays off.
    Keep(String, String),
    /// The time was up: is it on again?
    Back(String, String),
}
enum Done {
    Quiet,
    Off(Instant),
    Said(bool, String),
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    state: Option<(State, Vec<Change>)>,
    load: Job<(State, Vec<Change>)>,
    /// What is plugged in, looked at now and then: when it changes, everything is read again.
    glance: Job<Vec<String>>,
    plugged: Option<Vec<String>>,
    last: Option<Instant>,
    todo: VecDeque<Act>,
    work: Job<Result<Done, Fail>>,
    /// Done, but what is on the screen was read before.
    settled: Vec<Act>,
    asking: Option<Port>,
    said: Option<(bool, String)>,
    /// Device, name and when it comes back.
    back: Option<(String, String, Instant)>,
}

fn icon(k: Kind) -> &'static str {
    match k {
        Kind::Input | Kind::Keyboard => "Keyboard",
        Kind::Mouse => "Mouse",
        Kind::Gamepad => "Gamepad2",
        Kind::Storage => "HardDrive",
        Kind::Camera => "Camera",
        Kind::Audio => "Headphones",
        Kind::Serial => "Cpu",
        Kind::Bluetooth => "Bluetooth",
        Kind::Hid | Kind::Other => "Usb",
    }
}
fn kind<'a>(t: &'a I18n, k: Kind) -> &'a str {
    match k {
        Kind::Input => t.tx("Teclado e mouse", "Keyboard and mouse"),
        Kind::Keyboard => t.t("usbx.kind.keyboard"),
        Kind::Mouse => "Mouse",
        Kind::Gamepad => t.t("usbx.kind.gamepad"),
        Kind::Storage => t.t("usbx.kind.storage"),
        Kind::Camera => t.t("usbx.kind.camera"),
        Kind::Audio => t.t("usbx.kind.audio"),
        Kind::Serial => t.t("usbx.kind.serial"),
        Kind::Bluetooth => "Bluetooth",
        Kind::Hid => t.tx("Aparelho de controle", "Input device"),
        Kind::Other => t.tx("Aparelho USB", "USB device"),
    }
}
fn speed(t: &I18n, s: Speed) -> String {
    match s {
        Speed::Low => format!("{} Mb/s", t.num(1.5, 1)),
        Speed::Full => "12 Mb/s".into(),
        Speed::High => "480 Mb/s".into(),
        Speed::Super => "5 Gb/s".into(),
        Speed::Plus => "10 Gb/s".into(),
    }
}
fn rule(t: &I18n, r: Rule) -> (&'static str, &str, &str) {
    match r {
        Rule::Block => ("Ban", t.t("usbx.block"), t.tx("Teclado, mouse, controle e áudio continuam normais", "Keyboard, mouse, controller and audio keep working")),
        Rule::ReadOnly => ("Lock", t.t("usbx.readonly"), t.tx("Dá para abrir e copiar, mas nada é gravado neles", "They can be opened and copied, but nothing is written to them")),
        Rule::Suspend => ("Moon", t.tx("Economia de energia nas portas", "Power saving on the ports"), t.tx("Desligada, mouse e controle não acordam com atraso: bom para jogos", "Off, mouse and controller do not wake up late: good for games")),
    }
}

impl Act {
    fn run(self, title: String, t: &I18n) -> Result<Done, Fail> {
        match self {
            Act::Rule(r, on) => usb::set_rule(r, on, &title).map(|()| Done::Quiet),
            Act::Device(p, on) => usb::set_device(&p.id, on).map(|b| b.map_or(Done::Quiet, Done::Off)),
            Act::Eject(d) => match usb::eject(&d.id) {
                Ok(()) => Ok(Done::Said(true, t.t("usbx.ejected").replace("{d}", &letters(&d)))),
                Err(e) => Ok(Done::Said(false, format!("{} {e}", t.tx("A unidade ainda está em uso. Feche os arquivos abertos nela e tente de novo.", "The drive is still in use. Close the files open on it and try again.")).trim().into())),
            },
            Act::Undo(c) => usb::undo(&c).map(|()| Done::Quiet),
            Act::Keep(id, name) => usb::keep_off(&id, &name).map(|()| Done::Said(true, t.tx("Vai continuar desligado, mesmo depois de reiniciar.", "It stays off, even after a restart.").into())),
            Act::Back(id, name) => Ok(if usb::came_back(&id) { Done::Quiet } else {
                Done::Said(false, t.tx("\"{n}\" não voltou sozinho. Ligue-o na lista abaixo ou reinicie o Windows, que o traz de volta.", "\"{n}\" did not come back by itself. Turn it on in the list below or restart Windows, which brings it back.").replace("{n}", &name))
            }),
        }
    }
}
fn letters(d: &Drive) -> String {
    d.letters.iter().map(|l| format!("{l}:")).collect::<Vec<_>>().join(" ")
}
fn why(t: &I18n, e: Fail) -> String {
    match e {
        Fail::Gone => t.tx("O aparelho não está mais conectado.", "The device is no longer connected.").into(),
        Fail::Windows => t.tx("O Windows deste PC roda a partir desse aparelho: não dá para desligar.", "Windows runs from this device on this PC: it cannot be turned off.").into(),
        Fail::Text(e) if e == "busy" => t.tx("O aparelho está em uso e continua ligado. Feche o que estiver usando ele e tente de novo.", "The device is in use and stays on. Close what is using it and try again.").into(),
        Fail::Text(e) if e == "verify" => t.tx("O Windows não aplicou a mudança. Pode ser preciso reiniciar.", "Windows did not apply the change. A restart may be needed.").into(),
        Fail::Text(e) => format!("{} {e}", t.tx("Não foi possível alterar:", "Could not change it:")),
    }
}

impl Page {
    fn read(&mut self, ctx: &egui::Context) {
        self.load.start(ctx, || (usb::read(), usb::changes()));
    }
    fn act(&mut self, a: Act) {
        self.said = None;
        self.todo.push_back(a);
    }
    fn arrived(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some(r) = self.load.poll() {
            match r {
                Ok(s) => self.state = Some(s),
                Err(()) => {
                    self.state.get_or_insert_default();
                    self.said = Some((false, t.tx("Não foi possível ler as portas.", "The ports could not be read.").into()));
                }
            }
            self.settled.clear();
        }
        if let Some(r) = self.work.poll() {
            let did = self.todo.pop_front();
            match r.unwrap_or_else(|()| Err(Fail::Text(String::new()))) {
                Ok(d) => {
                    if let Some(Act::Device(p, _)) = &did {
                        // another device does not end the wait of this one
                        if let Done::Off(at) = d {
                            self.back = Some((p.id.clone(), p.name.clone(), at));
                        } else if self.back.as_ref().is_some_and(|b| b.0 == p.id) {
                            self.back = None;
                        }
                    }
                    if let Done::Said(ok, s) = d {
                        self.said = Some((ok, s));
                    }
                    self.settled.extend(did);
                }
                Err(e) => self.said = Some((false, why(t, e))),
            }
            self.read(ctx);
        }
        if !self.work.running() && let Some(a) = self.todo.front().cloned() {
            let t = t.clone();
            let title = if let Act::Rule(r, _) = &a { rule(&t, *r).1.to_string() } else { String::new() };
            self.work.start(ctx, move || a.run(title, &t));
        }
        // something was plugged in or taken out
        const EVERY: Duration = Duration::from_secs(2);
        if let Some(Ok(l)) = self.glance.poll() {
            let other = self.plugged.as_ref().is_some_and(|p| *p != l);
            self.plugged = Some(l);
            if other && !self.work.running() {
                self.read(ctx);
            }
        }
        if !self.glance.running() && self.last.is_none_or(|l| l.elapsed() >= EVERY) {
            self.last = Some(Instant::now());
            self.glance.start(ctx, usb_hub::plugged);
        }
        ctx.request_repaint_after(EVERY);
    }
    fn asked(&self) -> impl Iterator<Item = &Act> {
        self.todo.iter().rev().chain(self.settled.iter().rev())
    }
    /// The way it is, or is about to be.
    fn on(&self, p: &Port) -> bool {
        self.asked().find_map(|a| if let Act::Device(q, on) = a { (q.id == p.id).then_some(*on) } else { None }).unwrap_or(p.enabled)
    }

    /// The keyboard or mouse that is off for a moment, and the button that keeps it that way.
    fn countdown(&mut self, ui: &mut Ui, t: &I18n) {
        let Some((id, name, until)) = self.back.clone() else { return };
        let left = until.saturating_duration_since(Instant::now());
        let mut keep = false;
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui.set_min_height(52.0);
            // with less than a second the other program may already have looked
            keep = ui::at_right(ui, |ui| ui::act(ui, "Power", t.t("usbx.keepOff"), left > Duration::from_secs(1) && self.todo.is_empty()).clicked());
            let s = left.as_secs_f32();
            ui::ring(ui, 52.0, Some(s / REVERT as f32), P.warn, t.tx("Volta em", "Back in"), &s.ceil().to_string());
            ui.add_space(8.0);
            ui::lines(ui, &name, t.tx("Desligado por enquanto: volta sozinho quando o tempo acabar", "Off for now: it comes back by itself when the time is up"));
        }));
        ui.add_space(8.0);
        if keep {
            self.back = None;
            self.act(Act::Keep(id, name));
        } else if left.is_zero() && until.elapsed() > Duration::from_secs(4) && !self.work.running() {
            self.back = None;
            self.act(Act::Back(id, name));
        }
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }

    fn ports(&mut self, ui: &mut Ui, t: &I18n) {
        self.countdown(ui, t);
        let Some((s, _)) = &self.state else {
            ui::skeleton(ui, vec2(ui.available_width(), 132.0));
            ui.add_space(8.0);
            ui::grid(ui, 300.0, 6, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 74.0)));
            return;
        };
        let mut lit = ui.data(|d| d.get_temp::<String>(Id::unique("usb-lit"))).unwrap_or_default();
        let was = std::mem::take(&mut lit);
        panel(ui, t, s, &was, &mut lit);
        let mut act = None;
        if !s.drives.is_empty() {
            heading(ui, t.tx("Pode tirar", "Can be taken out"), None);
            ui::grid(ui, 420.0, s.drives.len(), |ui, i| {
                let d = &s.drives[i];
                let going = self.asked().any(|a| matches!(a, Act::Eject(x) if x.id == d.id));
                if drive(ui, t, d, going) {
                    act = Some(Act::Eject(d.clone()));
                }
            });
        }
        heading(ui, t.t("usbx.devices"), Some(t.t("usbx.controllers")));
        if s.ports.is_empty() {
            ui::empty(ui, "Usb", t.t("usbx.none"), "", |_| {});
        }
        let mut ask = None;
        ui::grid(ui, 300.0, s.ports.len().max(3), |ui, i| {
            let Some(p) = s.ports.get(i) else { return };
            let on = self.on(p);
            let mut now = on;
            let place = s.hubs.iter().find(|h| s.hubs.len() > 1 && h.id.eq_ignore_ascii_case(&p.hub)).map(|h| group(t, &s.hubs, h) + ", ").unwrap_or_default();
            if device(ui, t, p, &place, &mut now, was == p.id, &mut lit) {
                if now { act = Some(Act::Device(p.clone(), true)) } else { ask = Some(p.clone()) }
            }
        });
        ui.data_mut(|d| d.insert_temp(Id::unique("usb-lit"), lit));
        if ask.is_some() {
            self.asking = ask;
        }
        if let Some(a) = act {
            self.act(a);
        }
    }

    fn rules(&mut self, ui: &mut Ui, t: &I18n) {
        let Some((s, _)) = &self.state else {
            ui::skeleton(ui, vec2(ui.available_width(), 190.0));
            return;
        };
        let mut act = None;
        ui::card(ui, |ui| for (n, r) in [Rule::Block, Rule::ReadOnly, Rule::Suspend].into_iter().enumerate() {
            if n > 0 {
                ui.add_space(3.0);
                ui.separator();
                ui.add_space(3.0);
            }
            let now = s.rules.on(r);
            let shown = self.asked().find_map(|a| if let Act::Rule(x, on) = a { (*x == r).then_some(*on) } else { None }).or(now);
            let (icon, title, help) = rule(t, r);
            ui::setting(ui, icon, title, help, |ui| match shown {
                Some(mut on) => if ui::switch(ui, &mut on, title).changed() {
                    act = Some(Act::Rule(r, on));
                },
                None => _ = ui::badge(ui, t.tx("este Windows não tem", "this Windows does not have it"), P.muted),
            });
            if r == Rule::Block && s.rules.half_blocked() {
                ui::notice(ui, P.warn, t.tx("Bloqueio incompleto: SSDs e HDs USB rápidos ainda funcionam. Ligue de novo para bloquear todos.", "Incomplete block: fast USB SSDs and drives still work. Turn it on again to block them all."));
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui::icon(ui, "Info", 15.0, P.muted);
            ui.label(RichText::new(t.tx("As regras de pendrives valem para o que for conectado depois.", "The rules for flash drives apply to what is plugged in afterwards.")).size(12.5).color(P.muted));
        });
        if let Some(a) = act {
            self.act(a);
        }
    }

    fn seen(&self, ui: &mut Ui, t: &I18n) {
        let Some((s, _)) = &self.state else {
            ui::waiting(ui, t, None, 6, 46.0);
            return;
        };
        if s.seen.is_empty() {
            return ui::empty(ui, "HardDrive", t.tx("Nenhum pendrive por aqui", "No flash drive yet"), t.tx("Os pendrives e HDs que passarem por este PC aparecem nesta lista.", "Flash drives and disks that visit this PC show up in this list."), |_| {});
        }
        for x in &s.seen {
            ui.horizontal(|ui| {
                ui.set_min_height(44.0);
                ui::at_right(ui, |ui| if x.present {
                    ui::badge(ui, t.t("usbx.connected"), P.ok);
                });
                ui::glyph(ui, "HardDrive", if x.present { ui::here(ui.ctx()).tint } else { P.soft }, 32.0);
                ui.add_space(4.0);
                // Windows adds "USB Device" to the name that the stick gives itself
                let line = x.last.map_or(String::new(), |l| format!("{} {}", t.tx("Conectado pela última vez em", "Last plugged in on"), day(t, l)));
                ui::lines(ui, x.name.trim_end_matches(" USB Device"), &line);
            });
        }
    }

    fn changes(&mut self, ui: &mut Ui, t: &I18n) {
        let Some((s, l)) = &self.state else {
            ui::waiting(ui, t, None, 5, 46.0);
            return;
        };
        if l.is_empty() {
            return ui::empty(ui, "History", t.tx("Nada mudou por aqui", "Nothing changed here"), t.tx("Cada regra ou aparelho que você mudar fica anotado, com um botão para voltar.", "Each rule or device that you change is written down, with a button to go back."), |_| {});
        }
        let mut act = None;
        for (n, c) in l.iter().take(20).enumerate() {
            ui.horizontal(|ui| {
                ui.set_min_height(44.0);
                ui::at_right(ui, |ui| {
                    // when it is again as it was there is nothing to undo
                    if c.is_back(&s.rules) || c.device().and_then(|id| s.ports.iter().find(|p| p.id == id)).is_some_and(|p| self.on(p)) {
                        ui.label(RichText::new(t.tx("já voltou", "already back")).size(12.0).color(P.muted));
                        return;
                    }
                    let r = ui::act(ui, "Undo2", t.t("boot.undo"), self.todo.is_empty());
                    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {}", t.t("boot.undo"), c.what)));
                    if r.clicked() {
                        act = Some(Act::Undo(l[n].clone()));
                    }
                });
                ui::glyph(ui, if c.device().is_some() { "Usb" } else { "SlidersHorizontal" }, ui::here(ui.ctx()).tint, 32.0);
                ui.add_space(4.0);
                let what = match c.to() {
                    Some(true) => t.tx("Ligado em", "Turned on"),
                    Some(false) => t.tx("Desligado em", "Turned off"),
                    None => t.tx("Mudado em", "Changed"),
                };
                ui::lines(ui, &c.what, &format!("{what} {}", day(t, c.at)));
            });
        }
        if let Some(a) = act {
            self.act(a);
        }
    }
}

fn heading(ui: &mut Ui, name: &str, tip: Option<&str>) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        ui.label(RichText::new(name).font(theme::semibold(14.5)).color(P.strong));
        if let Some(s) = tip {
            ui::tip(ui, s);
        }
    });
    ui.add_space(-2.0);
}

/// "Group 2" for the ports of the PC, or the name of the hub that was plugged in.
fn group(t: &I18n, all: &[usb::Hub], h: &usb::Hub) -> String {
    if !h.root {
        return h.name.clone();
    }
    format!("{} {}", t.tx("Grupo", "Group"), 1 + all.iter().filter(|x| x.root).position(|x| x.id == h.id).unwrap_or(0))
}

/// The connectors of the PC as they look from outside, one group for each hub. `was`: the device under the mouse, here or in the list.
fn panel(ui: &mut Ui, t: &I18n, s: &State, was: &str, lit: &mut String) {
    const CELL: Vec2 = vec2(46.0, 44.0);
    const HEAD: f32 = 330.0;
    let tint = ui::here(ui.ctx()).tint;
    let all: Vec<&Socket> = s.hubs.iter().flat_map(|h| &h.sockets).collect();
    let (outside, free) = (all.iter().filter(|s| s.reach).count(), all.iter().filter(|s| s.reach && !s.used).count());
    let wide = ui.available_width();
    // where each connector goes, before the card is made: it is as tall as they need
    let room = wide - HEAD - 20.0;
    let (mut at, mut places, mut names) = (vec2(0.0, 0.0), vec![], vec![]);
    let many = s.hubs.len() > 1;
    let top = if many { 18.0 } else { 0.0 };
    let mut broke = false;
    for h in &s.hubs {
        let need = CELL.x * h.sockets.len() as f32;
        if at.x > 0.0 && (broke || at.x + need > room) {
            at = vec2(0.0, at.y + CELL.y + top + 6.0);
        }
        names.push((at, h));
        broke = false;
        for x in &h.sockets {
            if at.x + CELL.x > room {
                at = vec2(0.0, at.y + CELL.y);
                broke = true; // the next name would be over these
            }
            places.push((at, h, x));
            at.x += CELL.x;
        }
        at.x += 16.0;
    }
    let need = at.y + CELL.y + top;
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(wide, (need + 36.0).max(124.0)), Sense::hover());
        let (big, line) = (count(s.ports.len(), t.tx("1 aparelho", "1 device"), t.tx("{n} aparelhos", "{n} devices")), format!("{}, {}", count(outside, t.tx("1 porta", "1 port"), t.tx("{n} portas", "{n} ports")), count(free, t.tx("1 livre", "1 free"), t.tx("{n} livres", "{n} free"))));
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{big}. {line}")));
        ui.painter().add(ui::plate(r, P.card, P.line));
        let round = Rect::from_center_size(pos2(r.left() + 58.0, r.center().y), Vec2::splat(68.0));
        ui::glow(ui, r.shrink(1.0), round.center(), 300.0, tint, 0.10);
        ui::glyph_at(ui, "Usb", tint, round, 0.0);
        let left = round.right() + 20.0;
        let texts = [(t.tx("Portas USB", "USB ports"), theme::medium(12.0), tint), (&*big, theme::display(26.0), P.strong), (&*line, FontId::proportional(12.5), P.muted)].map(|(s, f, c)| ui::text_in(ui, s, f, c, r.left() + HEAD - left - 14.0, 1));
        let mut y = r.center().y - texts.iter().map(|g| g.size().y).sum::<f32>() / 2.0 - 1.0;
        for g in texts {
            let h = g.size().y;
            ui.painter().galley(pos2(left, y), g, P.text);
            y += h + 1.0;
        }
        let from = pos2(r.left() + HEAD, r.center().y - need / 2.0);
        if many {
            for (at, h) in names {
                let name = group(t, &s.hubs, h);
                let g = ui::text_in(ui, &name, FontId::proportional(11.0), P.muted, (CELL.x * h.sockets.len() as f32 - 4.0).max(48.0), 1);
                let area = Rect::from_min_size(from + at + vec2(4.0, 0.0), g.size());
                ui.painter().galley(area.min, g, P.muted);
                ui.interact(area, resp.id.with(&h.id), Sense::hover()).on_hover_text(&h.name);
            }
        }
        for (n, (at, h, x)) in places.into_iter().enumerate() {
            let cell = Rect::from_min_size(from + at + vec2(0.0, top), CELL);
            let p = s.ports.iter().find(|p| x.is(&p.hub, p.port));
            let area = ui.interact(cell, resp.id.with(("socket", n)), Sense::hover());
            if area.hovered() && let Some(p) = p {
                *lit = p.id.clone();
            }
            let hot = motion::on(ui.ctx(), area.id.with("hot"), area.hovered() || p.is_some_and(|p| p.id == was), motion::FAST);
            socket(ui, cell, x, p, tint, hot);
            let number = x.at.iter().map(|a| a.1.to_string()).collect::<Vec<_>>().join("/");
            let name = match p {
                Some(p) => p.name.clone(),
                None if x.used => t.tx("Um hub, com as portas dele ao lado", "A hub, with its ports beside").into(),
                None => t.tx("Livre", "Free").into(),
            };
            let line = format!("{} {number}{}{}", t.tx("Porta", "Port"), if x.round { ", USB-C" } else { "" }, if x.reach { "" } else { t.tx(", dentro do PC", ", inside the PC") });
            area.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}. {line}")));
            area.on_hover_ui(|ui| {
                ui.label(RichText::new(&name).color(P.strong));
                ui.label(RichText::new(format!("{line}\n{}", h.name)).size(12.0).color(P.muted));
            });
        }
    });
}
fn count(n: usize, one: &str, more: &str) -> String {
    (if n == 1 { one } else { more }).replace("{n}", &n.to_string())
}

/// A connector seen from the front: the frame and the tongue with its contacts, and above it what is plugged in.
fn socket(ui: &Ui, cell: Rect, x: &Socket, port: Option<&Port>, tint: Color32, hot: f32) {
    let p = ui.painter();
    let on = port.is_some_and(|p| p.enabled) || port.is_none() && x.used;
    let size = if x.round { vec2(26.0, 11.0) } else { vec2(34.0, 15.0) };
    let r = Rect::from_center_size(pos2(cell.center().x, cell.bottom() - 13.0), size);
    let edge = if on { tint } else { P.line_strong }.lerp_to_gamma(P.strong, 0.5 * hot);
    if x.used {
        p.rect_filled(r.expand(3.0), if x.round { 8.0 } else { 5.0 }, tint.gamma_multiply(if on { 0.10 + 0.12 * hot } else { 0.0 }));
    }
    let corner = if x.round { size.y / 2.0 } else { 2.5 };
    p.rect(r, corner, P.bg, Stroke::new(1.3, edge), StrokeKind::Inside);
    if x.round {
        p.rect_filled(r.shrink2(vec2(6.0, 4.3)), 1.0, edge);
    } else {
        // the tongue is at the top, like in a computer standing up
        let tongue = Rect::from_min_max(r.min + vec2(4.0, 3.0), pos2(r.right() - 4.0, r.top() + 7.5));
        p.rect_filled(tongue, 1.0, if on { tint.gamma_multiply(0.75) } else { P.line_strong });
        for n in 0..4 {
            p.vline(tongue.left() + 4.0 + n as f32 * (tongue.width() - 8.0) / 3.0, tongue.bottom() + 1.0..=tongue.bottom() + 3.0, Stroke::new(1.4, edge.gamma_multiply(0.7)));
        }
    }
    if x.used {
        let what = port.map_or("Network", |p| icon(p.kind));
        ui::icon_lit(ui, what, pos2(cell.center().x, cell.top() + 9.0), 15.0, if on { P.soft.lerp_to_gamma(P.strong, hot) } else { P.faint }, hot);
    }
}

/// What the line has room for: a number is never cut in the middle. Without room for all, the picture already says what kind of
/// device it is; then the last ones go to the hint.
fn fitting(parts: &[String], fits: impl Fn(&[String]) -> bool) -> &[String] {
    let n = parts.len();
    if n > 2 && !fits(parts) && fits(&parts[1..]) {
        return &parts[1..];
    }
    &parts[..(2..=n).rev().find(|k| fits(&parts[..*k])).unwrap_or(1.min(n))]
}
/// One device. True when its switch was moved.
fn device(ui: &mut Ui, t: &I18n, p: &Port, hub: &str, on: &mut bool, was: bool, lit: &mut String) -> bool {
    let tint = ui::here(ui.ctx()).tint;
    let mut parts = vec![kind(t, p.kind).to_string()];
    if let Some(l) = p.link.filter(|_| *on) {
        parts.push(speed(t, l.speed));
        parts.extend(l.milliamps.map(|m| format!("{m} mA")));
    }
    let place = format!("{hub}{} {}{}", if hub.is_empty() { t.tx("Porta", "Port") } else { t.tx("porta", "port") }, p.port, if p.inside { t.tx(", dentro do PC", ", inside the PC") } else { "" });
    let (note, color) = if p.problem != 0 && p.enabled {
        (t.tx("Com problema (código {c})", "Has a problem (code {c})").replace("{c}", &p.problem.to_string()), P.warn)
    } else if !*on {
        (format!("{}. {place}", t.tx("Desligado", "Turned off")), P.warn)
    } else if p.link.is_some_and(|l| l.faster) {
        (format!("{}. {place}", t.tx("Rende mais em USB 3", "Faster in USB 3")), P.muted)
    } else {
        (place, P.muted)
    };
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 78.0), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}. {}. {note}", p.name, parts.join(", "))));
        if !ui.is_rect_visible(r) {
            return false;
        }
        if resp.contains_pointer() {
            *lit = p.id.clone();
        }
        let hot = ui::surface(ui, r, &resp, tint, was).max(f32::from(u8::from(was)));
        ui::glyph_at(ui, icon(p.kind), if *on { tint } else { P.faint }, Rect::from_center_size(pos2(r.left() + 36.0, r.center().y), Vec2::splat(42.0)), hot);
        let side = Rect::from_center_size(pos2(r.right() - 34.0, r.center().y), vec2(36.0, 20.0));
        let mut c = ui.new_child(UiBuilder::new().id_salt("switch").max_rect(side).layout(Layout::left_to_right(Align::Center)));
        let moved = ui::switch(&mut c, on, &p.name).changed();
        let (left, wide) = (r.left() + 68.0, side.left() - r.left() - 80.0);
        let quiet = ui::quiet(hot);
        let line = |s: &str, f, c| ui::text_in(ui, s, f, c, wide, 1);
        let shown = fitting(&parts, |l| !line(&l.join("  "), FontId::proportional(12.0), quiet).elided);
        let texts = [line(&p.name, theme::medium(13.0), if *on { P.strong } else { P.soft }), line(&shown.join("  "), FontId::proportional(12.0), quiet), line(&note, FontId::proportional(12.0), if color == P.muted { quiet } else { color })];
        let cut = shown.len() < parts.len() || texts.iter().any(|g| g.elided);
        for (g, y) in texts.into_iter().zip([12.0, 31.0, 49.0]) {
            ui.painter().galley(pos2(left, r.top() + y), g, P.text);
        }
        if cut || p.parts.len() > 1 {
            resp.on_hover_ui(|ui| {
                ui.label(RichText::new(&p.name).color(P.strong));
                ui.label(RichText::new(parts.join("  ")).size(12.0).color(P.muted));
                ui.label(RichText::new(&note).size(12.0).color(P.muted));
                if p.parts.len() > 1 {
                    ui.label(RichText::new(p.parts.join("\n")).size(12.0).color(P.soft));
                }
            });
        }
        moved
    })
}

/// A drive that can be taken out. True when its button was clicked.
fn drive(ui: &mut Ui, t: &I18n, d: &Drive, going: bool) -> bool {
    let tint = ui::here(ui.ctx()).tint;
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 78.0), Sense::hover());
        let (name, line) = (format!("{} {}", letters(d), d.label), t.t("usbx.free").replace("{f}", &t.bytes(d.free as f64)).replace("{s}", &t.bytes(d.total as f64)));
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}. {line}")));
        let hot = ui::surface(ui, r, &resp, tint, false);
        ui::glyph_at(ui, "HardDrive", tint, Rect::from_center_size(pos2(r.left() + 36.0, r.center().y), Vec2::splat(42.0)), hot);
        let inside = Rect::from_min_max(pos2(r.left() + 68.0, r.top()), r.max - vec2(16.0, 0.0));
        let mut c = ui.new_child(UiBuilder::new().id_salt("eject").max_rect(inside).layout(Layout::right_to_left(Align::Center)));
        let clicked = if going {
            ui::spinner(&mut c);
            false
        } else {
            ui::act(&mut c, "Eject", t.tx("Ejetar", "Eject"), true).clicked()
        };
        let wide = c.min_rect().left() - inside.left() - 18.0;
        ui.painter().galley(pos2(inside.left(), r.top() + 13.0), ui::text_in(ui, &name, theme::medium(13.0), P.strong, wide, 1), P.strong);
        ui.painter().galley(pos2(inside.left(), r.top() + 32.0), ui::text_in(ui, &line, FontId::proportional(12.0), ui::quiet(hot), wide, 1), P.muted);
        let track = Rect::from_min_size(pos2(inside.left(), r.top() + 57.0), vec2(wide, 4.0));
        let full = if d.total == 0 { 0.0 } else { 1.0 - d.free as f32 / d.total as f32 };
        ui.painter().rect_filled(track, 2.0, P.line);
        ui.painter().rect_filled(track.with_max_x(track.left() + wide * full), 2.0, if full > 0.95 { P.bad } else if full > 0.85 { P.warn } else { tint });
        clicked
    })
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "rules" => Tab::Rules,
            "seen" => Tab::Seen,
            "history" => Tab::Changes,
            _ => Tab::Ports,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        if self.state.is_none() && !self.load.running() {
            self.read(&ctx);
        }
        self.arrived(&ctx, t);
        let mut again = false;
        ui::head(ui, t, |ui| {
            again = ui::again(ui, t, self.load.running() || !self.todo.is_empty());
        });
        if again {
            self.said = None;
            self.read(&ctx);
        }
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Ports, "Usb", t.tx("Portas", "Ports")), (Tab::Rules, "SlidersHorizontal", t.t("usbx.rules")), (Tab::Seen, "HardDrive", t.tx("Pendrives que passaram aqui", "Flash drives seen here")), (Tab::Changes, "History", t.tx("O que mudei", "What I changed"))]);
        if let Some((ok, s)) = &self.said {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
        }
        match self.tab {
            Tab::Ports => self.ports(ui, t),
            Tab::Rules => self.rules(ui, t),
            Tab::Seen => self.seen(ui, t),
            Tab::Changes => self.changes(ui, t),
        }
        if let Some(p) = &self.asking {
            let mut text = t.t(if p.input { "usbx.confirmInput" } else { "usbx.confirmOff" }).replace("{n}", &p.name);
            if p.kind == Kind::Storage {
                text += t.tx(" Feche antes os arquivos abertos nele: o que não foi gravado se perde.", " Close the files open on it first: anything not yet written is lost.");
            }
            if self.state.as_ref().is_some_and(|s| only_one(&s.0.ports, p)) {
                text += t.tx(" É o único deste tipo ligado agora.", " It is the only one of its kind that is on.");
            }
            if let Some(yes) = ui::confirm(&ctx, t, "usb off", &p.name, &text, t.tx("Desligar", "Turn off")) {
                let p = self.asking.take();
                if let Some(p) = p.filter(|_| yes) {
                    self.act(Act::Device(p, false));
                }
            }
        }
    }
}

/// Nothing else plugged in does the same.
fn only_one(all: &[Port], p: &Port) -> bool {
    !matches!(p.kind, Kind::Storage | Kind::Hid | Kind::Other) && !all.iter().any(|q| q.id != p.id && q.enabled && (q.kind == p.kind || p.input && q.kind == Kind::Input))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::screen;
    use crate::usb::Hub;
    use dh_core::i18n::Lang;
    use egui_kittest::kittest::Queryable;

    fn mouse() -> Port {
        Port { id: "x".into(), name: "Mouse Gamer".into(), kind: Kind::Mouse, port: 3, hub: "H".into(), enabled: true, problem: 0, input: true, parts: vec!["HID".into()], link: None, inside: false }
    }
    fn page(p: Port) -> Page {
        let d = Drive { id: "y".into(), letters: vec!['E'], label: "PEN".into(), free: 1 << 30, total: 4 << 30 };
        let hub = Hub { id: "H".into(), name: "Root".into(), root: true, sockets: (1..=6).map(|n| Socket { at: vec![("H".into(), n)], reach: true, used: n == 3, ..Default::default() }).collect() };
        Page { state: Some((State { ports: vec![p], hubs: vec![hub], drives: vec![d], ..Default::default() }, vec![])), ..Default::default() }
    }

    #[test]
    fn draws_and_counts_down() {
        for lang in [Lang::Pt, Lang::En] {
            let mut p = page(Port { enabled: false, problem: 22, ..mouse() });
            p.back = Some(("x".into(), "Mouse Gamer".into(), Instant::now() + Duration::from_secs(REVERT)));
            let mut h = screen(p, lang);
            h.run_steps(3);
            assert!(h.query_all_by_label_contains("Mouse Gamer").count() >= 2);
            assert!(h.query_by_label(if lang == Lang::Pt { "Manter desligado" } else { "Keep it off" }).is_some());
            for tab in [Tab::Rules, Tab::Seen, Tab::Changes] {
                h.state_mut().tab = tab;
                h.run_steps(2);
            }
        }
    }

    #[test]
    fn the_numbers_stay_when_the_line_is_short() {
        let p = ["Keyboard and mouse", "480 Mb/s", "500 mA"].map(String::from);
        let at = |room: usize| fitting(&p, |l| l.join("  ").len() <= room).join("  ");
        assert_eq!([at(40), at(30), at(12), at(5)], ["Keyboard and mouse  480 Mb/s  500 mA", "480 Mb/s  500 mA", "Keyboard and mouse", "Keyboard and mouse"]);
        assert_eq!(fitting(&p[..1], |_| false).len(), 1);
    }
    /// The question comes before anything is done, and says that nothing else can point.
    #[test]
    fn asks_before_turning_off() {
        let mut h = screen(page(mouse()), Lang::En);
        h.run_steps(3);
        h.get_by_role_and_label(Role::Switch, "Mouse Gamer").click();
        h.run_steps(3);
        assert!(h.query_by_label_contains("only one of its kind").is_some() && h.query_by_label_contains("20 seconds").is_some());
        assert!(h.state().todo.is_empty() && h.state().asking.is_some());
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(h.state().asking.is_none() && h.state().todo.is_empty());
    }

    #[test]
    fn the_only_one_of_its_kind() {
        let other = Port { id: "z".into(), ..mouse() };
        let both = Port { id: "k".into(), kind: Kind::Input, ..mouse() };
        assert!(only_one(&[mouse()], &mouse()) && !only_one(&[mouse(), other.clone()], &mouse()) && !only_one(&[mouse(), both], &mouse()));
        assert!(only_one(&[mouse(), Port { enabled: false, ..other }], &mouse()));
        assert!(!only_one(&[], &Port { kind: Kind::Storage, ..mouse() }));
    }

    /// The switch stays where the person put it until the ports are read again.
    #[test]
    fn a_change_is_shown_while_it_settles() {
        let mut p = page(mouse());
        assert!(p.on(&mouse()));
        p.act(Act::Device(mouse(), false));
        assert!(!p.on(&mouse()));
        p.settled.extend(p.todo.pop_front());
        assert!(!p.on(&mouse()));
        p.settled.clear();
        assert!(p.on(&mouse()));
    }
}
