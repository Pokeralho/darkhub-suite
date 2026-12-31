//! Each monitor as it stands on the desk, what it can do and does not, and the tests that fill it.
use crate::proof::{self, Proof};
use crate::screen::{self, Mode, Monitor, No};
use crate::trial::{Change, End, State, Trial, WAIT, What};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, activity, motion};
use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Mesh, Pos2, Rect, Response, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Page {
    list: Option<Vec<Monitor>>,
    read: Job<Vec<Monitor>>,
    at: Option<Instant>,
    /// The device of the monitor that was chosen.
    chosen: String,
    trial: Trial,
    proof: Proof,
    /// How the last change ended, when it was not kept.
    last: Option<(Color32, String)>,
    /// Something went back by itself at the start.
    returned: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(debug_assertions)]
    look: Option<(proof::Kind, usize)>,
    /// A picture with a monitor under its rate, and with the question of a change.
    #[cfg(debug_assertions)]
    posed: (bool, bool),
}

/// Another program or the person may change a monitor at any time.
const AGAIN: Duration = Duration::from_secs(4);

impl Page {
    fn read(&mut self, ctx: &egui::Context) {
        if !self.read.running() {
            self.at = Some(Instant::now());
            self.read.start(ctx, screen::read);
        }
    }
    fn try_it(&mut self, ctx: &egui::Context, m: &Monitor, what: What) {
        self.last = None;
        let ctx = ctx.clone();
        self.trial.start(Change { path: m.path.clone(), name: name(m, "Monitor"), what }, WAIT, move || ctx.request_repaint_of(egui::ViewportId::ROOT));
    }
    fn mode(&mut self, ctx: &egui::Context, m: &Monitor, now: Mode) {
        if now != m.now {
            self.try_it(ctx, m, What::Mode { was: m.now, now });
        }
    }
}

fn name(m: &Monitor, none: &str) -> String {
    if m.name.is_empty() { none.into() } else { m.name.clone() }
}
fn title(t: &I18n, m: &Monitor) -> String {
    name(m, if m.internal { t.tx("Tela do notebook", "Laptop screen") } else { "Monitor" })
}
fn why(t: &I18n, n: No) -> String {
    let s = match n.0 {
        -2 => t.tx("o monitor ou a conexão não aceita este modo", "the monitor or the connection does not take this mode"),
        1 => t.tx("o driver pede para reiniciar o PC", "the driver asks for a restart"),
        -5 => t.tx("o monitor não está mais conectado", "the monitor is no longer connected"),
        5 => t.tx("o Windows negou o acesso", "Windows denied access"),
        n => return format!("{} ({n})", t.tx("o driver de vídeo recusou", "the graphics driver refused")),
    };
    s.into()
}
fn what(t: &I18n, w: What, new: bool) -> String {
    match w {
        What::Mode { was, now } => {
            let m = if new { now } else { was };
            if was.size() == now.size() { format!("{} Hz", m.hz) } else { format!("{} x {}  ·  {} Hz", m.w, m.h, m.hz) }
        }
        What::Hdr { was, now } => format!("HDR {}", if if new { now } else { was } { t.tx("ligado", "on") } else { t.tx("desligado", "off") }),
    }
}

/// The desk: every monitor in its place and in its proportion. Gives the one that was clicked.
fn desk(ui: &mut Ui, t: &I18n, l: &[Monitor], chosen: usize) -> Option<usize> {
    let tall = if ui.available_width() > 800.0 { 268.0 } else { 220.0 };
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    ui.painter().add(ui::plate(all, P.card, P.line));
    let tint = ui::here(ui.ctx()).tint;
    ui::glow(ui, all.shrink(1.0), pos2(all.center().x, all.bottom() - 30.0), all.width() * 0.45, tint, 0.09);
    let floor = 38.0;
    let room = Rect::from_min_max(all.min + vec2(24.0, 18.0), all.max - vec2(24.0, floor + 12.0));
    let at = places(l, room);
    let mut clicked = None;
    for (i, m) in l.iter().enumerate() {
        let r = at[i];
        let resp = ui.interact(r.expand(4.0), ui.scope_id().with(("monitor", i)), Sense::click());
        let slow = m.slow();
        let line = format!("{} x {}", m.now.w, m.now.h);
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, i == chosen, format!("{}: {} Hz, {line}", title(t, m), m.now.hz)));
        if resp.clicked() {
            clicked = Some(i);
        }
        let on = i == chosen;
        let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::BASE);
        let lit = motion::on(ui.ctx(), resp.id.with("on"), on, motion::BASE);
        stand(ui, r, all.bottom() - 16.0, m.internal);
        let body = r.expand(5.0);
        let edge = if resp.has_focus() { P.corona } else { P.line_strong.lerp_to_gamma(tint, (0.4 * hot).max(lit)) };
        ui.painter().rect(body, 6.0, P.bg, Stroke::new(1.0 + 0.6 * lit, edge), StrokeKind::Inside);
        glass(ui, r, tint, 0.35 + 0.4 * hot.max(lit));
        // Hz is what the page is about: as large as the monitor lets it be
        let big = (r.height() * 0.30).min(r.width() * 0.22).clamp(13.0, 52.0);
        let hz = ui::text_in(ui, &m.now.hz.to_string(), theme::display(big), P.strong, r.width(), 1);
        let unit = ui::text_in(ui, "Hz", theme::medium((big * 0.38).max(9.0)), P.soft, 60.0, 1);
        let wide = hz.size().x + 4.0 + unit.size().x;
        let (x, y) = (r.center().x - wide / 2.0, r.center().y - hz.size().y * 0.58);
        let (base, under) = (y + hz.size().y * 0.80, y + hz.size().y);
        let dx = hz.size().x + 4.0;
        ui.painter().galley(pos2(x, y), hz, P.strong);
        let h = unit.size().y;
        ui.painter().galley(pos2(x + dx, base - h * 0.80), unit, P.soft);
        if r.height() > 70.0 {
            let g = ui::text_in(ui, &line, theme::mono(12.0), P.soft, r.width() - 8.0, 1);
            ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, under + 1.0), g, P.soft);
            let g = ui::text_in(ui, &title(t, m), theme::medium(12.0), P.text, r.width() - if m.primary { 34.0 } else { 18.0 }, 1);
            ui.painter().galley(r.min + vec2(9.0, 7.0), g, P.text);
            if m.primary {
                ui::icon_at(ui, "StarFill", pos2(r.right() - 14.0, r.top() + 15.0), 11.0, P.corona);
            }
        }
        if slow {
            let g = ui::text_in(ui, &format!("{} {} Hz", t.tx("faz", "does"), m.best()), theme::semibold(11.5), P.ink, r.width() - 14.0, 1);
            let b = Rect::from_center_size(pos2(r.center().x, r.bottom() - 15.0), g.size() + vec2(16.0, 6.0));
            ui.painter().rect_filled(b, 8.0, P.warn);
            ui.painter().galley(b.center() - g.size() / 2.0, g, P.ink);
        }
    }
    clicked
}
/// Where each one goes on the drawing: the desktop of Windows, as large as it fits, with a little air between them.
fn places(l: &[Monitor], room: Rect) -> Vec<Rect> {
    let r = |m: &Monitor| Rect::from_min_max(pos2(m.at[0] as f32, m.at[1] as f32), pos2(m.at[2] as f32, m.at[3] as f32));
    let all = l.iter().map(r).reduce(|a, b| a | b).unwrap_or(Rect::from_min_size(Pos2::ZERO, vec2(16.0, 9.0)));
    let k = (room.width() / all.width().max(1.0)).min(room.height() / all.height().max(1.0));
    let from = pos2(room.center().x - all.width() * k / 2.0, room.bottom() - all.height() * k);
    let air = if l.len() > 1 { 7.0 } else { 0.0 };
    l.iter().map(|m| Rect::from_min_size(from + (r(m).min - all.min) * k, r(m).size() * k).shrink(air)).collect()
}
/// The dusk of the house on the glass, and the light of the window that falls on it.
fn glass(ui: &Ui, r: Rect, tint: Color32, power: f32) {
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    p.rect_filled(r, 2.0, P.panel);
    ui::glow(ui, r, pos2(r.center().x, r.bottom()), r.height() * 1.25, tint, 0.36 * power);
    let c = pos2(r.center().x, r.bottom() + r.height() * 0.72);
    p.circle_filled(c, r.height() * 0.86, P.bg);
    ui::crescent(&p, c, r.height() * 0.86, r.height() * 0.022 + 1.0, -std::f32::consts::FRAC_PI_2, tint.gamma_multiply(power));
    let mut m = Mesh::default();
    let (a, b) = (r.left() + r.width() * 0.62, r.left() + r.width() * 0.86);
    let lean = r.height() * 0.35;
    for (x, y, k) in [(a, r.top(), 0.05), (b, r.top(), 0.05), (b - lean, r.bottom(), 0.0), (a - lean, r.bottom(), 0.0)] {
        m.colored_vertex(pos2(x, y), Color32::WHITE.gamma_multiply(k));
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(Shape::mesh(m));
}
fn stand(ui: &Ui, r: Rect, floor: f32, laptop: bool) {
    let p = ui.painter();
    let (c, body) = (r.center().x, P.raised);
    if laptop {
        let w = r.width() * 0.60 + 10.0;
        let top = r.bottom() + 6.0;
        let pts = vec![pos2(c - w * 0.86, top), pos2(c + w * 0.86, top), pos2(c + w, top + 9.0), pos2(c - w, top + 9.0)];
        p.add(Shape::convex_polygon(pts, body, Stroke::new(1.0, P.line_strong)));
        return;
    }
    // one above another has no foot
    if floor - r.bottom() > 60.0 {
        return;
    }
    let w = (r.width() * 0.055).clamp(5.0, 14.0);
    p.add(Shape::convex_polygon(vec![pos2(c - w, r.bottom()), pos2(c + w, r.bottom()), pos2(c + w * 1.3, floor - 3.0), pos2(c - w * 1.3, floor - 3.0)], body, Stroke::NONE));
    let foot = Rect::from_center_size(pos2(c, floor - 2.0), vec2(w * 9.0, 6.0));
    p.rect(foot, 3.0, body, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
}

/// Said aloud: this monitor gives less than it can. True: fix it.
fn loud(ui: &mut Ui, t: &I18n, m: &Monitor, many: bool, busy: bool) -> bool {
    let (now, best) = (m.now.hz, m.best());
    motion::staged(ui, |ui| {
        let narrow = ui.available_width() < 700.0;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.warn.gamma_multiply(0.7)));
        ui::glow(ui, r.shrink(1.0), r.left_center(), 320.0, P.warn, 0.10);
        let mut c = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(20.0, 12.0))).layout(Layout::left_to_right(Align::Center)));
        let ui = &mut c;
        let label = t.tx("Taxa em uso", "Rate in use");
        let left = ui::ring(ui, 78.0, Some(now as f32 / best as f32), P.warn, label, &now.to_string()).rect.right() + 20.0;
        let (fix, right) = ui::at_right(ui, |ui| {
            let fix = if busy {
                ui::spinner(ui);
                false
            } else {
                ui::play(ui, &if narrow { format!("{best} Hz") } else { format!("{} {best} Hz", t.tx("Usar", "Use")) }, true).clicked()
            };
            (fix, ui.min_rect().left() - 12.0)
        });
        let who = if many { title(t, m) } else { t.tx("Seu monitor", "Your monitor").into() };
        let head = t.tx("{m} faz {b} Hz e está em {n}", "{m} does {b} Hz and is at {n}").replace("{m}", &who).replace("{b}", &best.to_string()).replace("{n}", &now.to_string());
        let line = t.tx("{x} vezes mais quadros na tela, sem custo.", "{x} times as many frames on the screen, for free.").replace("{x}", &t.num(f64::from(best) / f64::from(now.max(1)), 1));
        headline(ui, Rect::from_x_y_ranges(left..=right.max(left + 40.0), r.y_range()), &head, &line);
        fix
    })
}
/// Between the ring and the button, in the middle of the card.
fn headline(ui: &mut Ui, room: Rect, head: &str, line: &str) {
    let fit = |s, rows| ui::text_in(ui, head, theme::display(s), P.strong, room.width(), rows);
    let a = [20.0, 17.0, 15.0].into_iter().map(|s| fit(s, 1)).find(|g| !g.elided).unwrap_or_else(|| fit(15.0, 2));
    let b = ui::text_in(ui, line, FontId::proportional(13.0), P.soft, room.width(), 2);
    let y = a.size().y + 4.0;
    let r = Rect::from_center_size(room.center(), vec2(room.width(), y + b.size().y));
    let resp = ui.interact(r, ui.scope_id().with("headline"), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{head}. {line}")));
    ui.painter().galley(r.min, a, P.strong);
    ui.painter().galley(r.min + vec2(0.0, y), b, P.soft);
}

/// A rate to choose. The strokes under the number are the pictures that fit in the same time.
fn rate(ui: &mut Ui, hz: u32, top: u32, on: bool, size: Vec2) -> Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, format!("{hz} Hz")));
    let tint = ui::here(ui.ctx()).tint;
    let hot = ui::surface(ui, r, &resp, tint, on);
    let g = ui::text_in(ui, &hz.to_string(), theme::display(19.0), P.strong, r.width() - 34.0, 1);
    let x = r.left() + 13.0;
    let wide = g.size().x;
    ui.painter().galley(pos2(x, r.top() + 9.0), g, P.strong);
    ui.painter().text(pos2(x + wide + 4.0, r.top() + 27.5), Align2::LEFT_BOTTOM, "Hz", theme::medium(11.0), ui::quiet(hot));
    let track = Rect::from_min_max(pos2(x, r.bottom() - 17.0), pos2(r.right() - 13.0, r.bottom() - 9.0));
    let n = ((track.width() / 3.0) * hz as f32 / top.max(1) as f32).round().max(2.0) as usize;
    let c = if on { tint } else { P.faint.lerp_to_gamma(tint, hot) };
    for i in 0..n {
        ui.painter().vline(track.left() + track.width() * i as f32 / (n - 1) as f32, track.y_range(), Stroke::new(1.2, c));
    }
    resp
}
/// A resolution to choose, drawn in its proportion beside the largest one.
fn size(ui: &mut Ui, s: (u32, u32), top: (u32, u32), mark: Option<&str>, on: bool, area: Vec2) -> Response {
    let (r, resp) = ui.allocate_exact_size(area, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, format!("{} x {} {}", s.0, s.1, mark.unwrap_or_default())));
    let tint = ui::here(ui.ctx()).tint;
    let hot = ui::surface(ui, r, &resp, tint, on);
    let most = Rect::from_min_size(r.min + vec2(12.0, 11.0), vec2(48.0, r.height() - 22.0));
    let k = (most.width() / top.0.max(1) as f32).min(most.height() / top.1.max(1) as f32);
    let full = Rect::from_min_size(pos2(most.left(), most.center().y - top.1 as f32 * k / 2.0), vec2(top.0 as f32, top.1 as f32) * k);
    let mine = Rect::from_min_size(pos2(full.left(), full.bottom() - s.1 as f32 * k), vec2(s.0 as f32, s.1 as f32) * k);
    ui.painter().rect_stroke(full, 3.0, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
    let c = if on { tint } else { P.faint.lerp_to_gamma(tint, hot) };
    ui.painter().rect(mine, 3.0, c.gamma_multiply(0.22), Stroke::new(1.4, c), StrokeKind::Inside);
    let x = most.right() + 11.0;
    let a = ui::text_in(ui, &format!("{} x {}", s.0, s.1), theme::medium(13.0), P.strong, r.right() - x - 8.0, 1);
    let b = mark.map(|m| ui::text_in(ui, m, FontId::proportional(11.5), ui::quiet(hot), r.right() - x - 8.0, 1));
    let tall = a.size().y + b.as_ref().map_or(0.0, |b| b.size().y + 1.0);
    let (y, h) = (r.center().y - tall / 2.0, a.size().y);
    ui.painter().galley(pos2(x, y), a, P.strong);
    if let Some(b) = b {
        ui.painter().galley(pos2(x, y + h + 1.0), b, P.muted);
    }
    resp
}
/// The lowest rates are for films: with many they give way, except for the one in use.
fn worth(rates: &[u32], now: u32) -> Vec<u32> {
    let cut = rates.len().saturating_sub(10);
    rates.iter().enumerate().filter(|(i, hz)| *i >= cut || **hz == now).map(|x| *x.1).collect()
}
/// The ones worth a tile: the same proportion as the panel, the largest first. The others are in the list.
fn common(m: &Monitor) -> Vec<(u32, u32)> {
    let all = m.sizes();
    let top = m.native().or(all.first().copied()).unwrap_or(m.now.size());
    let same = |s: &(u32, u32)| (s.0 as f32 / s.1 as f32 - top.0 as f32 / top.1 as f32).abs() < 0.02;
    let mut l: Vec<_> = all.iter().copied().filter(|s| same(s) && s.1.min(s.0) >= 720).take(6).collect();
    if !l.contains(&m.now.size()) {
        l.truncate(5);
        l.push(m.now.size());
    }
    l
}

/// One thing about the monitor: an icon, how much, and what it is.
fn fact(ui: &mut Ui, icon: &'static str, label: &str, value: &str, tip: &str) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{label}: {value}")));
    ui.painter().add(ui::plate(r, P.card, P.line));
    let tint = ui::here(ui.ctx()).tint;
    ui::icon_at(ui, icon, pos2(r.left() + 24.0, r.center().y), 18.0, tint);
    let w = r.width() - 54.0;
    let a = ui::text_in(ui, value, theme::medium(13.5), if value == "--" { P.muted } else { P.strong }, w, 1);
    let b = ui::text_in(ui, label, FontId::proportional(11.5), P.muted, w, 1);
    let cut = a.elided;
    let h = a.size().y;
    ui.painter().galley(pos2(r.left() + 44.0, r.center().y - h - 0.5), a, P.strong);
    ui.painter().galley(pos2(r.left() + 44.0, r.center().y + 1.5), b, P.muted);
    if cut || !tip.is_empty() {
        resp.on_hover_text(if cut && !tip.is_empty() { format!("{value}\n{tip}") } else if cut { value.into() } else { tip.into() });
    }
}

impl Page {
    fn controls(&mut self, ui: &mut Ui, t: &I18n, m: &Monitor) {
        let (busy, ctx) = (self.trial.busy(), ui.ctx().clone());
        ui.add_enabled_ui(!busy, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                ui::section(ui, t.tx("Taxa de atualização", "Refresh rate"));
                if let Some(h) = m.held_back() {
                    ui::badge(ui, &t.tx("etiqueta: {h} Hz", "label: {h} Hz").replace("{h}", &h.to_string()), P.warn);
                    ui::tip(ui, t.tx("O monitor diz que chega a mais Hz do que esta conexão oferece. O cabo, um adaptador ou a entrada usada costuma ser o motivo: tente DisplayPort ou um cabo HDMI mais novo.", "The monitor says that it reaches more Hz than this connection offers. The cable, an adapter or the port in use is usually why: try DisplayPort or a newer HDMI cable."));
                }
            });
            let rates = m.rates(m.now.size());
            let top = m.modes.iter().map(|x| x.hz).max().unwrap_or(m.now.hz);
            let shown = worth(&rates, m.now.hz);
            let mut ask = None;
            if rates.is_empty() {
                ui::help(ui, t.tx("O driver de vídeo não informa os modos desta tela.", "The graphics driver does not list the modes of this screen."));
            }
            ui::grid(ui, 104.0, shown.len(), |ui, i| {
                let hz = shown[i];
                if rate(ui, hz, top, hz == m.now.hz, vec2(ui.available_width(), 62.0)).clicked() {
                    ask = Some(Mode { hz, ..m.now });
                }
            });
            // the best rate only exists with fewer pixels
            let faster = m.modes.iter().filter(|x| x.hz > m.best() + 2).max_by_key(|x| (x.hz, x.w * x.h));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui::section(ui, t.tx("Resolução", "Resolution"));
                if let Some(f) = faster {
                    ui::badge(ui, &format!("{} Hz {} {} x {}", f.hz, t.tx("em", "at"), f.w, f.h), P.soft);
                }
                let (all, few) = (m.sizes(), common(m));
                if all.len() > few.len() {
                    ui::at_right(ui, |ui| {
                        ui.name_inputs(t.tx("Todas as resoluções", "All resolutions"), |ui| {
                            ui::combo("sizes").selected_text(t.tx("Todas", "All")).width(110.0).show_ui(ui, |ui| {
                                for s in all.iter().filter(|s| s.1 >= 600) {
                                    if ui.selectable_label(*s == m.now.size(), format!("{} x {}", s.0, s.1)).clicked() {
                                        ask = m.at_size(*s);
                                    }
                                }
                            });
                        });
                    });
                }
            });
            let (few, native) = (common(m), m.native());
            let top = native.or(few.first().copied()).unwrap_or(m.now.size());
            ui::grid(ui, ui::even(ui.available_width(), 158.0, few.len()), few.len(), |ui, i| {
                let s = few[i];
                let best = m.rates(s).last().map(|h| format!("{} {h} Hz", t.tx("até", "up to")));
                let mark = if native == Some(s) { Some(t.tx("a do painel", "the panel's own").to_string()) } else { best };
                if size(ui, s, top, mark.as_deref(), s == m.now.size(), vec2(ui.available_width(), 56.0)).clicked() {
                    ask = m.at_size(s);
                }
            });
            if let Some(x) = ask {
                self.mode(&ctx, m, x);
            }
        });
    }
    fn facts(&mut self, ui: &mut Ui, t: &I18n, m: &Monitor) {
        let c = m.colour;
        let hdr = c.and_then(|c| c.hdr);
        let ctx = ui.ctx().clone();
        let size = match m.inches() {
            Some(i) => format!("{}\"  ·  {} ppi", t.num(f64::from(i), 1).trim_end_matches(",0").trim_end_matches(".0"), m.density().map_or(0.0, f32::round)),
            None => "--".into(),
        };
        let colour = c.map_or("--".into(), |c| format!("{} bits  ·  {}", c.bits, c.code));
        let vrr = m.label.vrr.map_or("--".into(), |(a, b)| format!("{a} {} {b} Hz", t.tx("a", "to")));
        let plug = if m.internal { t.tx("Interna", "Built in") } else if m.plug.is_empty() { "--" } else { m.plug };
        let items: [(&'static str, &str, String, &str); 5] = [
            ("Palette", t.tx("Cor por canal", "Colour per channel"), colour, t.tx("4:4:4 e RGB mostram o texto nítido. 4:2:2 e 4:2:0 economizam cor para caber no cabo.", "4:4:4 and RGB show sharp text. 4:2:2 and 4:2:0 save colour to fit in the cable.")),
            ("Activity", t.tx("Taxa variável (VRR)", "Variable rate (VRR)"), vrr, t.tx("Faixa que o monitor declara para acompanhar os quadros do jogo (FreeSync, HDMI VRR). Em DisplayPort muitos não a declaram: -- não quer dizer que não tem.", "Range that the monitor declares to follow the frames of the game (FreeSync, HDMI VRR). On DisplayPort many do not declare it: -- does not mean that it has none.")),
            ("Expand", t.tx("Tamanho", "Size"), size, ""),
            ("Plug", t.tx("Conexão", "Connection"), plug.into(), ""),
            ("Type", t.tx("Escala do Windows", "Windows scale"), format!("{:.0}%", m.scale * 100.0), ""),
        ];
        ui::grid(ui, ui::even(ui.available_width(), 240.0, items.len() + 1), items.len() + 1, |ui, i| {
            let Some(i) = i.checked_sub(1) else {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
                let mut on = hdr == Some(true);
                let tint = ui::here(ui.ctx()).tint;
                ui.painter().add(ui::plate(r, if on { P.raised } else { P.card }, if on { tint.gamma_multiply(0.7) } else { P.line }));
                ui::icon_at(ui, "Sparkles", pos2(r.left() + 24.0, r.center().y), 18.0, tint);
                let state = match hdr {
                    Some(true) => t.tx("Ligado", "On"),
                    Some(false) => t.tx("Desligado", "Off"),
                    None if c.is_none() => "--",
                    None => t.tx("Sem suporte", "Not supported"),
                };
                let b = ui::text_in(ui, state, theme::medium(13.5), if hdr.is_some() { P.strong } else { P.muted }, r.width() - 100.0, 1);
                let h = b.size().y;
                ui.painter().galley(pos2(r.left() + 44.0, r.center().y - h - 0.5), b, P.strong);
                ui.painter().text(pos2(r.left() + 44.0, r.center().y + 1.5), Align2::LEFT_TOP, "HDR", FontId::proportional(11.5), P.muted);
                if hdr.is_some() {
                    let at = Rect::from_center_size(pos2(r.right() - 32.0, r.center().y), vec2(36.0, 20.0));
                    let mut c = ui.new_child(UiBuilder::new().id_salt("hdr").max_rect(at));
                    let busy = self.trial.busy();
                    let was = on;
                    if c.add_enabled_ui(!busy, |ui| ui::switch(ui, &mut on, "HDR")).inner.changed() {
                        self.try_it(&ctx, m, What::Hdr { was, now: on });
                    }
                }
                return;
            };
            let (icon, label, value, tip) = &items[i];
            fact(ui, icon, label, value, tip);
        });
    }

    /// "Do you see this?", with the time that is left.
    fn question(&mut self, ui: &Ui, t: &I18n, state: State) {
        match state {
            State::Asking(c, until) => {
                let left = until.saturating_duration_since(Instant::now()).as_secs_f32();
                let m = ui::modal(ui.ctx(), egui::Id::unique("display-keep")).show(ui.ctx(), |ui| {
                    ui.set_width(430.0);
                    ui.horizontal(|ui| {
                        ui::ring(ui, 84.0, Some(left / WAIT.as_secs_f32()), P.corona, t.tx("Segundos", "Seconds"), &left.ceil().to_string());
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.add_space(8.0);
                            ui.label(RichText::new(t.tx("A imagem está boa?", "Is the picture good?")).font(theme::display(20.0)).color(P.strong));
                            ui.label(RichText::new(format!("{}  ·  {}", c.name, what(t, c.what, true))).color(P.text));
                            ui.label(RichText::new(format!("{} {}.", t.tx("Sem resposta, volta para", "Without an answer it goes back to"), what(t, c.what, false))).size(12.0).color(P.muted));
                        });
                    });
                    ui.add_space(12.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let yes = ui::go(ui, "Check", t.tx("Manter", "Keep"), true);
                        let no = ui::act(ui, "Undo2", t.tx("Voltar", "Go back"), true);
                        // Enter goes back: it is what a person presses when the screen went black
                        if ui.memory(|m| m.focused()).is_none() {
                            no.request_focus();
                        }
                        (yes.clicked(), no.clicked())
                    }).inner
                });
                if m.inner.0 {
                    self.trial.answer(true);
                } else if m.inner.1 || m.should_close() {
                    self.trial.answer(false);
                }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            State::Ended(c, e) => {
                // it is said on the page until the next change; the list already shows what is
                let (color, text) = match e {
                    End::Kept => {
                        activity::add("display", &c.name, &what(t, c.what, true));
                        self.trial.seen();
                        return;
                    }
                    End::Back => (P.soft, format!("{}: {} {}.", c.name, t.tx("voltou para", "back to"), what(t, c.what, false))),
                    End::Refused(n) => (P.bad, format!("{} {}: {}.", t.tx("Não deu para usar", "Could not use"), what(t, c.what, true), why(t, n))),
                    End::NoNote => (P.bad, t.tx("O disco não deixou guardar como voltar, então nada foi mudado.", "The disk did not let the way back be saved, so nothing was changed.").into()),
                    End::Stuck(n) => (P.bad, format!("{} {}: {}.", t.tx("O Windows não voltou para", "Windows did not go back to"), what(t, c.what, false), why(t, n))),
                };
                self.last = Some((color, text));
                self.trial.seen();
            }
            _ => {}
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        let (trial, back, ctx2) = (self.trial.clone(), self.returned.clone(), ctx.clone());
        std::thread::spawn(move || {
            if trial.recover() {
                back.store(true, std::sync::atomic::Ordering::Relaxed);
                ctx2.request_repaint_of(egui::ViewportId::ROOT);
            }
        });
        self.read(ctx); // the menu already says when a monitor runs under its rate
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.proof.close();
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.proof.close();
        self.trial.leave()
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let m = self.list.as_ref()?.iter().find(|m| m.slow())?;
        Some((t.tx("{n} de {b} Hz", "{n} of {b} Hz").replace("{n}", &m.now.hz.to_string()).replace("{b}", &m.best().to_string()), P.warn))
    }
    #[cfg(debug_assertions)]
    fn open_tab(&mut self, tab: &str) {
        // `--shot display x.png 3 look:3:1`: a test drawn on the page, to see it without a window over the screen
        let mut p = tab.split(':').skip(1).filter_map(|n| n.parse().ok());
        self.posed = (["slow", "ask"].contains(&tab), tab == "ask");
        self.look = p.next().and_then(|n: usize| Some((*proof::ALL.get(n)?, p.next().unwrap_or(0))));
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        #[cfg(debug_assertions)]
        if let Some((k, step)) = self.look {
            let r = ui.clip_rect();
            return proof::paint(ui.painter(), r, k, step, false, 1.45, Some(144.0), t);
        }
        let mut broke = false;
        if let Some(r) = self.read.poll() {
            broke = r.is_err();
            self.list = r.ok().or(self.list.take());
        }
        let asking = !matches!(self.trial.state(), State::Rest);
        if let State::Ended(..) = self.trial.state() {
            self.at = None; // what is there now, not what was asked
        }
        if !self.read.running() && !broke && self.at.is_none_or(|a| a.elapsed() > AGAIN) && (self.list.is_none() || asking || ui.input(|i| i.focused)) {
            self.read(ui.ctx());
        }
        ui.ctx().request_repaint_after(AGAIN);
        let state = self.trial.state();
        #[cfg(debug_assertions)]
        let state = if self.posed.1 {
            let m = |hz| Mode { w: 2560, h: 1440, hz };
            State::Asking(Change { path: String::new(), name: "Odyssey G5".into(), what: What::Mode { was: m(60), now: m(165) } }, Instant::now() + Duration::from_secs(11))
        } else {
            state
        };
        self.question(ui, t, state);
        self.proof.show(ui.ctx(), t);
        ui::head(ui, t, |ui| {
            let again = self.list.is_none() && self.read.running();
            if ui::again(ui, t, again) {
                self.read(ui.ctx());
            }
            if ui::act(ui, "MonitorCog", t.tx("Tela no Windows", "Display in Windows"), true).clicked() {
                dh_core::sys::open_settings("ms-settings:display");
            }
        });
        #[cfg(debug_assertions)]
        if self.posed.0 && let Some(m) = self.list.as_mut().and_then(|l| l.iter_mut().find(|m| m.primary)) {
            m.now.hz = 60;
        }
        let Some(l) = self.list.clone() else {
            if ui::waiting(ui, t, broke.then_some(t.tx("Os monitores não puderam ser lidos.", "The monitors could not be read.")), 2, 180.0) {
                self.read(ui.ctx());
            }
            return;
        };
        if self.returned.load(std::sync::atomic::Ordering::Relaxed) {
            ui::notice(ui, P.soft, t.tx("O DarkHub fechou no meio de uma mudança de tela, e o modo de antes voltou.", "DarkHub closed in the middle of a change of the screen, and the mode from before is back."));
        }
        if let Some((c, s)) = &self.last {
            ui::notice(ui, *c, s);
        }
        if l.is_empty() {
            return ui::empty(ui, "Monitor", t.tx("Nenhum monitor", "No monitor"), t.tx("O Windows não informou nenhuma tela ligada.", "Windows did not report any screen that is on."), |_| ());
        }
        let busy = self.trial.busy();
        let slow: Vec<&Monitor> = l.iter().filter(|m| m.slow()).collect();
        for m in &slow {
            if ui.push_id(&m.gdi, |ui| loud(ui, t, m, l.len() > 1, busy)).inner {
                self.mode(ui.ctx(), m, Mode { hz: m.best(), ..m.now });
            }
        }
        let chosen = l.iter().position(|m| m.path == self.chosen).or(l.iter().position(|m| m.slow())).or(l.iter().position(|m| m.primary)).unwrap_or(0);
        if let Some(i) = desk(ui, t, &l, chosen) {
            self.chosen = l[i].path.clone();
        }
        let m = &l[chosen];
        ui.add_space(2.0);
        self.facts(ui, t, m);
        ui.add_space(4.0);
        self.controls(ui, t, m);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Testes em tela cheia", "Full screen tests"));
            if l.len() > 1 {
                ui::badge(ui, &title(t, m), P.soft);
            }
        });
        ui::grid(ui, ui::even(ui.available_width(), 168.0, proof::ALL.len()), proof::ALL.len(), |ui, i| {
            if proof::tile(ui, proof::ALL[i], t).clicked() {
                self.proof.open(proof::ALL[i], m.index, m.now.hz);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::tests::monitor;
    use egui_kittest::kittest::Queryable;
    #[test]
    fn the_desk_is_drawn_as_it_is() {
        let at = |a: [i32; 4]| Monitor { at: a, ..Default::default() };
        let room = Rect::from_min_size(pos2(10.0, 10.0), vec2(900.0, 200.0));
        let l = places(&[at([0, 0, 2560, 1440]), at([-1080, -240, 0, 1680])], room);
        assert!(l.iter().all(|r| room.expand(0.5).contains_rect(*r)), "{l:?}");
        assert!(l[1].right() < l[0].left() && l[1].top() < l[0].top() && l[1].bottom() > l[0].bottom());
        assert!(l[1].height() > l[1].width() && l[0].width() > l[0].height());
        assert_eq!(places(&[], room).len(), 0);
    }
    #[test]
    fn the_resolutions_worth_a_tile() {
        let l = [(2560, 1440, 60), (1920, 1080, 60), (1920, 1200, 60), (1280, 720, 60), (1024, 768, 60), (640, 480, 60)];
        let m = monitor(Mode { w: 1024, h: 768, hz: 60 }, &l);
        assert_eq!(common(&m), [(2560, 1440), (1920, 1080), (1280, 720), (1024, 768)], "and the one in use, whatever it is");
    }
    #[test]
    fn the_rate_in_use_is_always_there() {
        let l = [24, 25, 30, 50, 60, 75, 85, 100, 120, 144, 165, 180, 200, 240];
        assert_eq!(worth(&l, 240), l[4..]);
        assert_eq!(worth(&l, 24), [&l[..1], &l[4..]].concat());
        assert_eq!(worth(&l[..3], 30), l[..3]);
    }
    #[test]
    fn the_warning_does_not_cover_itself() {
        for wide in [1026.0, 700.0, 420.0] {
            let m = monitor(Mode { w: 2560, h: 1440, hz: 60 }, &[(2560, 1440, 60), (2560, 1440, 165)]);
            let mut ready = false;
            let mut h = egui_kittest::Harness::builder().with_size(vec2(wide, 160.0)).build_ui(move |ui| {
                if !std::mem::replace(&mut ready, true) {
                    return theme::install(ui.ctx()); // fonts exist from the next pass on
                }
                loud(ui, &I18n::new(dh_core::i18n::Lang::Pt), &m, true, false);
            });
            h.run_steps(30);
            let at = |w: &str| h.get_by_label_contains(w).rect();
            let (ring, text, go) = (at("Taxa em uso"), at("vezes mais"), h.get_by_role(egui::accesskit::Role::Button).rect());
            assert!(ring.right() < text.left() && text.right() < go.left(), "{wide}: {ring:?} {text:?} {go:?}");
        }
    }
    #[test]
    fn what_changes_is_said_and_no_more() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let m = |hz, w| Mode { w, h: 1080, hz };
        let hz = What::Mode { was: m(60, 1920), now: m(144, 1920) };
        assert_eq!((what(&t, hz, true), what(&t, hz, false)), ("144 Hz".into(), "60 Hz".into()));
        assert_eq!(what(&t, What::Mode { was: m(60, 1920), now: m(60, 1280) }, true), "1280 x 1080  ·  60 Hz");
        for (was, now) in [(true, false), (false, true)] {
            let w = What::Hdr { was, now };
            let word = |on| if on { "HDR ligado" } else { "HDR desligado" };
            assert_eq!((what(&t, w, true), what(&t, w, false)), (word(now).to_string(), word(was).to_string()));
        }
    }
}
