//! What the hands hold: a controller, the keyboard and the mouse, drawn, and lit where they are pressed.
use crate::board::{self, Layout};
use crate::pad::{self, Id, Kind, Pad, Reader, Stick, key};
use crate::rate::standard;
use crate::raw::{Keys, Listener, Mouse};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui;
use dh_core::{Cx, chart, motion};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use std::time::Duration;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    #[default]
    Pad,
    Keyboard,
    Mouse,
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    pads: Option<Reader>,
    chosen: Option<Id>,
    /// For one of the two: a program has one listener, and nothing is heard that is not on screen.
    ear: Option<(Tab, Result<Listener, String>)>,
    layout: Option<Layout>,
    /// Made-up devices, for a picture of a window that is not in front.
    #[cfg(debug_assertions)]
    posed: bool,
}
impl Page {
    /// Windows gives keys and movements only to the window in front.
    fn live(&self, ui: &Ui) -> bool {
        #[cfg(debug_assertions)]
        if self.posed {
            return true;
        }
        ui.input(|i| i.focused)
    }
}

/// A drawing in white on nothing that takes the colour it is given: `body` is what goes inside the picture.
fn art(ui: &Ui, name: &'static str, size: Vec2, body: &str, r: Rect, color: Color32) {
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} {}" fill="#fff">{body}</svg>"##, size.x, size.y);
    egui::Image::from_bytes(format!("bytes://dh-hand-{name}.svg"), svg.into_bytes()).fit_to_exact_size(r.size()).tint(color).paint_at(ui, r);
}
fn outline(d: &str) -> String {
    format!(r##"<path d="{d}" fill="none" stroke="#fff" stroke-width="2.4" stroke-linejoin="round"/>"##)
}
fn filled(d: &str) -> String {
    format!(r##"<path d="{d}"/>"##)
}

// ---- controller

const PAD: Vec2 = vec2(400.0, 268.0);
const XBOX: &str = "M116 40C132 32 150 36 160 44H240C250 36 268 32 284 40C318 52 342 90 356 138C371 188 380 238 352 250C327 260 306 224 285 197C275 184 264 180 250 180H150C136 180 125 184 115 197C94 224 73 260 48 250C20 238 29 188 44 138C58 90 82 52 116 40Z";
const SONY: &str = "M102 44C118 34 146 36 152 42H248C254 36 282 34 298 44C322 54 340 92 354 140C368 190 380 236 356 250C336 260 318 236 300 206C292 192 284 186 270 186H130C116 186 108 192 100 206C82 236 64 260 44 250C20 236 32 190 46 140C60 92 78 54 102 44Z";

struct Places {
    sticks: [Pos2; 2],
    cross: Pos2,
    face: Pos2,
    back: Pos2,
    start: Pos2,
    home: Pos2,
}
fn at(k: Kind) -> Places {
    match k {
        Kind::Xbox => Places { sticks: [pos2(116.0, 94.0), pos2(244.0, 142.0)], cross: pos2(156.0, 142.0), face: pos2(284.0, 94.0), back: pos2(180.0, 94.0), start: pos2(220.0, 94.0), home: pos2(200.0, 64.0) },
        Kind::PlayStation => Places { sticks: [pos2(153.0, 148.0), pos2(247.0, 148.0)], cross: pos2(104.0, 98.0), face: pos2(296.0, 98.0), back: pos2(142.0, 64.0), start: pos2(258.0, 64.0), home: pos2(200.0, 146.0) },
    }
}

/// The controller, with everything that is pressed lit.
fn controller(ui: &mut Ui, t: &I18n, p: &Pad, tall: f32) {
    let k = (tall / PAD.y).min(ui.available_width() / PAD.x);
    let (all, resp) = ui.allocate_exact_size(vec2(ui.available_width(), PAD.y * k), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, format!("{} {}", t.tx("Desenho do controle", "Drawing of the controller"), p.name)));
    let r = Rect::from_center_size(all.center(), PAD * k);
    let tint = ui::here(ui.ctx()).tint;
    let to = |q: Pos2| r.min + q.to_vec2() * k;
    let on = |bit: u32| p.now.keys & bit != 0;
    let seen = |bit: u32| p.seen & bit != 0;
    // at rest, pressed before, pressed now
    let fill = |bit: u32| if on(bit) { P.corona } else if seen(bit) { P.card.lerp_to_gamma(tint, 0.35) } else { P.bg };
    let edge = |bit: u32| Stroke::new(1.3, if on(bit) { P.corona_hover } else if seen(bit) { tint } else { P.line_strong });
    let ink = |bit: u32| if on(bit) { P.ink } else if seen(bit) { P.strong } else { P.soft };
    // triggers fill from below; the shoulders cover their foot
    for (i, x) in [(0usize, 122.0), (1, 278.0)] {
        let v = p.now.triggers[i];
        let b = Rect::from_min_max(to(pos2(x - 25.0, 5.0)), to(pos2(x + 25.0, 38.0)));
        let line = if p.pulled[i] > 0.9 { tint } else { P.line_strong };
        ui.painter().rect(b, 9.0 * k, P.bg, Stroke::new(1.3, line), StrokeKind::Inside);
        let inside = b.shrink(2.0);
        ui.painter().rect_filled(inside.with_min_y(inside.bottom() - inside.height() * v), 7.0 * k, P.corona);
    }
    for (bit, x) in [(key::LB, 125.0), (key::RB, 275.0)] {
        let b = Rect::from_center_size(to(pos2(x, 43.0)), vec2(68.0, 17.0) * k);
        ui.painter().rect(b, 7.0 * k, fill(bit), edge(bit), StrokeKind::Inside);
    }
    let (name, line, path) = match p.kind {
        Kind::Xbox => ("xbox", "xbox-line", XBOX),
        Kind::PlayStation => ("sony", "sony-line", SONY),
    };
    art(ui, name, PAD, &filled(path), r, P.raised);
    art(ui, line, PAD, &outline(path), r, P.line_strong);
    let c = at(p.kind);
    let q = ui.painter();
    if p.kind == Kind::PlayStation {
        let b = Rect::from_center_size(to(pos2(200.0, 80.0)), vec2(92.0, 54.0) * k);
        q.rect(b, 7.0 * k, if on(key::TOUCH) { P.corona } else { P.card }, edge(key::TOUCH), StrokeKind::Inside);
    }
    // the four of the thumb
    let faces = [(key::DOWN, vec2(0.0, 1.0), "A"), (key::RIGHT, vec2(1.0, 0.0), "B"), (key::LEFT, vec2(-1.0, 0.0), "X"), (key::UP, vec2(0.0, -1.0), "Y")];
    for (bit, way, letter) in faces {
        let (m, s) = (to(c.face + way * 21.0), 12.5 * k);
        q.circle(m, s, fill(bit), edge(bit));
        let pen = Stroke::new(1.6 * k, ink(bit));
        let d = s * 0.42;
        match (p.kind, bit) {
            (Kind::Xbox, _) => _ = q.text(m, Align2::CENTER_CENTER, letter, theme::semibold(12.5 * k), ink(bit)),
            (_, key::DOWN) => {
                q.line_segment([m - Vec2::splat(d), m + Vec2::splat(d)], pen);
                q.line_segment([m + vec2(-d, d), m + vec2(d, -d)], pen);
            }
            (_, key::RIGHT) => _ = q.circle_stroke(m, d * 1.1, pen),
            (_, key::LEFT) => _ = q.rect_stroke(Rect::from_center_size(m, Vec2::splat(d * 2.0)), 0.0, pen, StrokeKind::Middle),
            _ => _ = q.add(Shape::closed_line(vec![m + vec2(0.0, -d * 1.15), m + vec2(d * 1.1, d * 0.75), m + vec2(-d * 1.1, d * 0.75)], pen)),
        }
    }
    // the cross
    let m = to(c.cross);
    let (arm, half) = (25.0 * k, 8.0 * k);
    for (bit, way) in [(key::PAD_UP, vec2(0.0, -1.0)), (key::PAD_DOWN, vec2(0.0, 1.0)), (key::PAD_LEFT, vec2(-1.0, 0.0)), (key::PAD_RIGHT, vec2(1.0, 0.0))] {
        let side = way.rot90() * half;
        let pts = vec![m + way * half * 0.25, m + way * half + side, m + way * arm + side, m + way * arm - side, m + way * half - side];
        q.add(Shape::convex_polygon(pts, fill(bit), edge(bit)));
    }
    for (bit, m) in [(key::BACK, c.back), (key::START, c.start)] {
        let size = if p.kind == Kind::Xbox { vec2(15.0, 9.0) } else { vec2(8.0, 16.0) };
        q.rect(Rect::from_center_size(to(m), size * k), 4.0 * k, fill(bit), edge(bit), StrokeKind::Inside);
    }
    // XInput does not say when the middle one is pressed: Windows keeps it
    if p.kind == Kind::Xbox {
        ui::crescent(q, to(c.home), 10.0 * k, 3.0 * k, -0.9, P.faint);
    } else {
        q.circle(to(c.home), 8.0 * k, fill(key::HOME), edge(key::HOME));
    }
    for (i, bit) in [(0, key::LS), (1, key::RS)] {
        let (m, v) = (to(c.sticks[i]), p.now.sticks[i]);
        q.circle(m, 27.0 * k, P.bg, Stroke::new(1.3, P.line_strong));
        let v = vec2(v.x, -v.y);
        if v.length() > 0.08 {
            ui::crescent(q, m, 27.0 * k, 6.0 * k * v.length().min(1.0), v.angle(), tint);
        }
        let cap = m + v * 10.0 * k;
        q.circle(cap, 18.0 * k, fill(bit), edge(bit));
        q.circle_stroke(cap, 11.5 * k, Stroke::new(1.0, ink(bit).gamma_multiply(0.45)));
    }
}

/// How bad it is that a stick does not stop in the middle.
fn drift(t: &I18n, rest: f32) -> (&str, Color32) {
    match (rest * 100.0).round() as u32 {
        0..=5 => (t.tx("Normal", "Normal"), P.ok),
        6..=12 => (t.tx("Desvio leve", "Slight drift"), P.warn),
        _ => (t.tx("Com desvio", "Drifts"), P.bad),
    }
}
fn stick(ui: &mut Ui, t: &I18n, s: &Stick, now: Vec2, title: &str, press: bool) {
    const TALL: f32 = 196.0;
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        let tint = ui::here(ui.ctx()).tint;
        let side = (TALL - 24.0).min(r.width() * 0.5);
        let box_ = Rect::from_center_size(pos2(r.left() + 12.0 + side / 2.0, r.center().y), Vec2::splat(side));
        let (c, full) = (box_.center(), side / 2.0 / 1.2);
        let to = |v: Vec2| c + vec2(v.x, -v.y) * full;
        let p = ui.painter();
        p.circle(c, full, P.bg, Stroke::new(1.0, P.line_strong));
        p.hline(c.x - full..=c.x + full, c.y, Stroke::new(1.0, P.line));
        p.vline(c.x, c.y - full..=c.y + full, Stroke::new(1.0, P.line));
        // the edge that was reached, over the circle that it should be
        let point = |i: usize, v: f32| to(v * Vec2::angled((i as f32 + 0.5) / pad::SECTORS as f32 * std::f32::consts::TAU));
        for run in s.edge.iter().enumerate().collect::<Vec<_>>().split(|e| *e.1 == 0.0) {
            if run.len() > 1 {
                p.add(Shape::line(run.iter().map(|(i, v)| point(*i, **v)).collect(), Stroke::new(1.8, tint)));
            }
        }
        if s.edge.first().is_some_and(|a| *a > 0.0) && s.edge.last().is_some_and(|z| *z > 0.0) {
            p.line_segment([point(pad::SECTORS - 1, s.edge[pad::SECTORS - 1]), point(0, s.edge[0])], Stroke::new(1.8, tint));
        }
        let verdict = s.rest.map(|v| drift(t, v));
        if let (Some(z), Some((_, color))) = (s.zone(), verdict) {
            p.circle(c, z as f32 / 100.0 * full, color.gamma_multiply(0.16), Stroke::new(1.2, color));
        }
        let n = s.trail.len();
        for (i, w) in s.trail.iter().zip(s.trail.iter().skip(1)).enumerate() {
            p.line_segment([to(w.0.1), to(w.1.1)], Stroke::new(2.0, P.corona.gamma_multiply(0.65 * i as f32 / n as f32)));
        }
        p.circle(to(now), if press { 8.0 } else { 5.5 }, P.corona, Stroke::new(2.0, P.card));
        // what it means
        let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(box_.right() + 16.0, r.top() + 16.0), r.max - vec2(12.0, 10.0))));
        let ui = &mut c;
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new(title).font(theme::semibold(13.5)).color(P.strong));
        match (s.rest, verdict) {
            (Some(v), Some((word, color))) => {
                let g = |v: f32| t.num(f64::from(v * 100.0), 1) + "%";
                ui.label(RichText::new(g(v)).font(theme::display(30.0)).color(P.strong)).on_hover_text(t.tx("Quanto ele ficou longe do meio, solto, na pior vez.", "How far from the middle it stayed, released, the worst time."));
                ui.label(RichText::new(t.tx("fora do centro", "off center")).size(12.0).color(P.muted));
                ui::badge(ui, word, color);
                ui.add_space(2.0);
                ui.label(RichText::new(format!("{} {}%", t.tx("Zona morta:", "Dead zone:"), s.zone().unwrap_or(0))).size(12.5).color(P.text)).on_hover_text(t.tx("O menor valor que, nas opções do jogo, esconde esse desvio.", "The lowest value that, in the options of the game, hides this drift."));
            }
            _ => _ = ui.add(egui::Label::new(RichText::new(t.tx("Solte por um segundo para medir o desvio", "Let it go for a second to measure the drift")).size(12.5).color(P.soft)).wrap()),
        }
        ui.add_space(4.0);
        let round = match s.error() {
            Some(e) => format!("{} {}", t.tx("Erro do círculo:", "Circle error:"), t.num(f64::from(e * 100.0), 1) + "%"),
            None if s.turned() > 0.0 => format!("{} {:.0}%", t.tx("Volta:", "Turn:"), s.turned() * 100.0),
            None => t.tx("Gire na borda para medir o círculo", "Turn it along the edge to measure the circle").into(),
        };
        ui.add(egui::Label::new(RichText::new(&round).size(12.5).color(P.soft)).wrap());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{title}. {} {round}", verdict.map_or("", |v| v.0))));
    });
}

/// A number with its name, and a line under it.
fn number(ui: &mut Ui, icon: &'static str, tint: Color32, label: &str, value: &str, detail: &str) {
    ui::metric(ui, ui::Metric { icon, tint, label, value, detail, level: None, alarm: false, link: false });
}

impl Page {
    fn pad_tab(&mut self, ui: &mut Ui, t: &I18n) {
        let live = self.live(ui);
        let reader = self.pads.get_or_insert_with(|| Reader::new(ui.ctx()));
        reader.pause(!live);
        let l = reader.pads();
        let Some(p) = l.iter().find(|p| Some(&p.id) == self.chosen.as_ref()).or(l.first()) else {
            ui::empty(ui, "Gamepad2", t.tx("Ligue um controle", "Connect a controller"), t.tx("Por cabo, Bluetooth ou adaptador. Funciona com os de Xbox e compatíveis, DualShock 4 e DualSense; outros, só se um programa os apresentar como Xbox.", "By cable, Bluetooth or adapter. It works with Xbox and compatible ones, DualShock 4 and DualSense; others, only if a program presents them as Xbox."), |ui| _ = ui::spinner(ui));
            return;
        };
        if l.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                for (n, x) in l.iter().enumerate() {
                    if ui::pick(ui, x.id == p.id, format!("{}  {}", n + 1, x.name)).clicked() {
                        self.chosen = Some(x.id.clone());
                    }
                }
            });
        }
        let wide = ui.available_width();
        let beside = wide > 760.0;
        let facts = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            let hz = p.rate.now().or(p.rate.best);
            let rate = hz.map_or("--".into(), |h| format!("{h:.0} Hz"));
            // XInput is asked a thousand times a second: faster than that is not seen
            let detail = if hz.is_none() { t.tx("Mexa um analógico", "Move a stick").to_string() } else { format!("{} ms", t.num(1000.0 / f64::from(hz.unwrap_or(1.0)), 1)) };
            let tint = ui::here(ui.ctx()).tint;
            let battery = p.battery.map(|(v, c)| (format!("{:.0}%", v * 100.0), if c { t.tx("Carregando", "Charging") } else { t.tx("Bateria", "Battery") }));
            let cells = if battery.is_some() { 2 } else { 1 };
            ui::grid(ui, 128.0, cells, |ui, i| match (i, &battery) {
                (1, Some((v, s))) => number(ui, "Battery", tint, t.tx("Carga", "Charge"), v, s),
                _ => number(ui, "Activity", tint, t.tx("Respostas", "Reports"), &rate, &detail),
            });
            ui.add_space(2.0);
            ui::section(ui, t.tx("Gatilhos", "Triggers"));
            for (i, word) in [(0, "LT"), (1, "RT")] {
                let word = if p.kind == Kind::Xbox { word } else if i == 0 { "L2" } else { "R2" };
                ui.horizontal(|ui| {
                    ui.add_sized([24.0, 16.0], egui::Label::new(RichText::new(word).font(theme::medium(12.0)).color(P.soft)));
                    let v = p.now.triggers[i];
                    let w = ui.available_width() - 52.0;
                    let (r, _) = ui.allocate_exact_size(vec2(w, 10.0), Sense::hover());
                    ui.painter().rect_filled(r, 5.0, P.line);
                    ui.painter().rect_filled(r.with_max_x(r.left() + r.width() * v), 5.0, P.corona);
                    // how far it went: a worn one does not reach the end
                    if p.pulled[i] > 0.0 {
                        ui.painter().vline(r.left() + r.width() * p.pulled[i], r.y_range().expand(2.0), Stroke::new(1.5, tint));
                    }
                    ui.label(RichText::new(format!("{:.0}%", v * 100.0)).font(theme::mono(12.0)).color(P.text));
                });
            }
            ui.add_space(2.0);
            ui::section(ui, t.tx("Vibração", "Vibration"));
            match p.id {
                Id::Slot(slot) => _ = ui.horizontal_wrapped(|ui| {
                    let on = reader.shaking();
                    for (motor, word) in [(0, t.tx("Esquerda, forte", "Left, strong")), (1, t.tx("Direita, leve", "Right, light"))] {
                        let r = ui::act(ui, "Activity", word, true);
                        if on == Some(motor) {
                            ui.painter().rect_stroke(r.rect, 9.0, Stroke::new(1.5, P.corona), StrokeKind::Inside);
                        }
                        if r.clicked() {
                            reader.shake(slot, motor);
                        }
                    }
                }),
                Id::Device(_) => _ = ui::help(ui, t.tx("O teste de vibração funciona nos controles de Xbox.", "The vibration test works on Xbox controllers.")),
            }
        };
        if beside {
            ui.horizontal_top(|ui| {
                ui.allocate_ui(vec2(wide - 310.0, 330.0), |ui| ui::card(ui, |ui| controller(ui, t, p, 296.0)));
                ui.add_space(4.0);
                ui.vertical(facts);
            });
        } else {
            ui::card(ui, |ui| controller(ui, t, p, 270.0));
            facts(ui);
        }
        ui::grid(ui, 330.0, 2, |ui, i| {
            let name = if i == 0 { t.tx("Analógico esquerdo", "Left stick") } else { t.tx("Analógico direito", "Right stick") };
            stick(ui, t, &p.sticks[i], p.now.sticks[i], name, p.now.keys & if i == 0 { key::LS } else { key::RS } != 0);
        });
        // the trail goes away also when nothing new comes
        if p.sticks.iter().any(|s| s.trail.len() > 1) {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }

    fn listen(&mut self, ctx: &egui::Context) {
        if self.ear.as_ref().is_none_or(|e| e.0 != self.tab) {
            self.ear = None; // the one before gives its place back first
            self.ear = Some((self.tab, Listener::new(ctx, self.tab == Tab::Keyboard)));
        }
    }

    fn keyboard_tab(&mut self, ui: &mut Ui, t: &I18n) {
        self.listen(ui.ctx());
        let live = self.live(ui);
        let mut layout = *self.layout.get_or_insert_with(board::detect);
        let Some((_, Ok(ear))) = &self.ear else { return deaf(ui, t, &self.ear) };
        let (k, now) = ear.with(|s| {
            if !live {
                s.keys.lost();
            }
            (s.keys.clone(), ear.now())
        });
        let wide = ui.available_width();
        let unit = ((wide - 34.0) / board::SIZE.x).min(54.0);
        let tall = unit * board::SIZE.y + 34.0;
        let (r, resp) = ui.allocate_exact_size(vec2(wide, tall), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, t.tx("Teclado. Cada tecla apertada fica marcada.", "Keyboard. Each pressed key stays marked.")));
        // the keys are for the drawing: Tab, arrows and Space do not move the page. Ctrl+K still opens the search and leaves.
        let free = ui.memory(|m| m.focused()).is_none();
        if resp.clicked() || free && live {
            resp.request_focus();
        }
        if resp.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
            ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_))));
        }
        ui.painter().add(ui::plate(r, P.card, P.line));
        board::paint(ui, r.shrink(17.0), layout, &k, now, live);
        ui.horizontal(|ui| {
            for (l, name) in [(Layout::Abnt2, "ABNT2"), (Layout::Ansi, "ANSI"), (Layout::Iso, "ISO")] {
                ui::choice(ui, &mut layout, l, name);
            }
            if !live {
                ui.label(RichText::new(t.tx("Clique no DarkHub para continuar", "Click DarkHub to go on")).color(P.warn));
            }
        });
        self.layout = Some(layout);
        let tint = ui::here(ui.ctx()).tint;
        let all = board::keys(layout);
        let seen = all.iter().filter(|c| k.all.get(&c.code).is_some_and(|p| p.count > 0)).count();
        let faulty = worst(t, &k, &all);
        ui::grid(ui, ui::even(ui.available_width(), 190.0, 4), 4, |ui, i| match i {
            0 => _ = ui::metric(ui, ui::Metric { icon: "Keyboard", tint, label: t.tx("Teclas que responderam", "Keys that answered"), value: &format!("{seen} / {}", all.len()), detail: t.tx("Aperte todas, uma por uma", "Press them all, one by one"), level: Some(seen as f32 / all.len() as f32), alarm: false, link: false }),
            1 => number(ui, "Layers", tint, t.tx("Juntas agora", "Together now"), &k.held().to_string(), t.tx("Segure várias ao mesmo tempo", "Hold several at once")),
            2 => number(ui, "Trophy", tint, t.tx("Máximo de uma vez", "Most at once"), &k.most.to_string(), if k.most >= 6 { t.tx("Bom para jogos", "Good for games") } else { t.tx("Tente 6 ou mais", "Try 6 or more") }),
            _ => match &faulty {
                Some((n, what)) => number(ui, "AlertTriangle", P.bad, t.tx("Repetidas sozinhas", "Repeated by themselves"), &n.to_string(), what),
                None => number(ui, "CheckCircle", P.ok, t.tx("Repetidas sozinhas", "Repeated by themselves"), "0", t.tx("Nenhuma tecla com defeito", "No faulty key")),
            },
        });
        if k.held() > 0 || k.all.values().any(|p| p.fault_at.is_some_and(|f| now - f < 1.0)) {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }

    fn mouse_tab(&mut self, ui: &mut Ui, t: &I18n) {
        self.listen(ui.ctx());
        let Some((_, Ok(ear))) = &self.ear else { return deaf(ui, t, &self.ear) };
        let (m, now) = (ear.with(|s| {
            if s.mouse.line.back().is_some_and(|l| ear.now() - l.0 > 14.0) {
                s.mouse.line.clear(); // nothing left to draw, nothing left to move
            }
            s.mouse.clone()
        }), ear.now());
        let tint = ui::here(ui.ctx()).tint;
        let wide = ui.available_width();
        let beside = wide > 720.0;
        let left = if beside { 300.0 } else { wide };
        const TALL: f32 = 344.0;
        let right = |ui: &mut Ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
            ui.painter().add(ui::plate(r, P.card, P.line));
            speed(ui, t, &m, now, r, &resp);
        };
        ui.horizontal_top(|ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(left, TALL), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, t.tx("Mouse. Clique aqui com cada botão.", "Mouse. Click here with each button.")));
            ui.painter().add(ui::plate(r, P.card, P.line));
            mouse(ui, &m, now, Rect::from_center_size(r.center() - vec2(0.0, 12.0), vec2(168.0, 268.0)));
            ui.painter().text(pos2(r.center().x, r.bottom() - 20.0), Align2::CENTER_CENTER, t.tx("Clique aqui com cada botão, devagar", "Click here with each button, slowly"), FontId::proportional(12.0), P.muted);
            if beside {
                ui.add_space(2.0);
                right(ui);
            }
        });
        if !beside {
            right(ui);
        }
        let names = [t.tx("Esquerdo", "Left"), t.tx("Direito", "Right"), t.tx("Do meio", "Middle"), t.tx("Voltar", "Back"), t.tx("Avançar", "Forward")];
        ui::grid(ui, ui::even(ui.available_width(), 158.0, 6), 6, |ui, i| {
            if let Some(b) = m.buttons.get(i) {
                let ms = b.least.map_or(String::new(), |g| format!("{} {} ms", t.tx("em", "in"), t.num(g * 1000.0, 0)));
                let (icon, tint, detail) = match (b.count, b.faults) {
                    (0, _) => ("MousePointerClick", P.faint, t.tx("Ainda não clicado", "Not clicked yet").to_string()),
                    (_, 0) => ("CheckCircle", P.ok, t.tx("Sem clique duplo falso", "No false double click").to_string()),
                    (_, 1) => ("AlertTriangle", P.bad, format!("{} {ms}", t.tx("1 clique falso", "1 false click"))),
                    (_, n) => ("AlertTriangle", P.bad, format!("{n} {} {ms}", t.tx("cliques falsos", "false clicks"))),
                };
                return number(ui, icon, tint, names[i], &b.count.to_string(), &detail);
            }
            let (icon, color, detail) = if m.jumps > 0 {
                ("AlertTriangle", P.bad, format!("{} {}", m.jumps, t.tx("saltos para trás", "jumps back")))
            } else if m.wheel == [0, 0] {
                ("Sort", P.faint, t.tx("Ainda não girada", "Not turned yet").to_string())
            } else {
                ("CheckCircle", P.ok, t.tx("Sem saltos", "No jumps").to_string())
            };
            number(ui, icon, color, t.tx("Roda  ↑ / ↓", "Wheel  ↑ / ↓"), &format!("{} / {}", m.wheel[0], m.wheel[1]), &detail);
        });
        let fresh = |a: Option<f64>| a.is_some_and(|a| now - a < 0.5);
        if m.buttons.iter().any(|b| b.down || fresh(b.fault_at)) || fresh(m.last_turn.map(|l| l.1)) {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let _ = tint;
    }
}

fn deaf(ui: &mut Ui, t: &I18n, ear: &Option<(Tab, Result<Listener, String>)>) {
    if let Some((_, Err(e))) = ear {
        ui::notice(ui, P.bad, &format!("{} {e}", t.tx("O Windows não deixou ler o dispositivo:", "Windows did not let the device be read:")));
    }
}
/// How many repeats there were, and the key with the most.
fn worst(t: &I18n, k: &Keys, all: &[board::Key]) -> Option<(u32, String)> {
    let (code, p) = k.all.iter().filter(|p| p.1.faults > 0).max_by_key(|p| (p.1.faults, std::cmp::Reverse(*p.0)))?;
    let name = all.iter().find(|c| c.code == *code).map_or("?", |c| if c.code == 0x39 { t.tx("Espaço", "Space") } else { c.label });
    Some((k.faults(), format!("{name}: {} ms", t.num(p.least.unwrap_or(0.0) * 1000.0, 0))))
}

// ---- mouse

const MOUSE: Vec2 = vec2(168.0, 268.0);
const BODY: &str = "M84 6C128 6 152 40 153 92C154 116 158 140 158 168C158 226 130 262 84 262C38 262 10 226 10 168C10 140 14 116 15 92C16 40 40 6 84 6Z";
const LEFT: &str = "M78 9C40 11 20 42 19 90L17 118C34 128 56 132 78 133Z";
const RIGHT: &str = "M90 9C128 11 148 42 149 90L151 118C134 128 112 132 90 133Z";
const FORWARD: &str = "M12 128C5 129 3 134 4 142L5 158C8 160 11 160 13 159C12 148 13 138 14 129Z";
const BACK: &str = "M13 165C10 164 7 164 5 165L6 180C7 188 10 192 17 192C15 184 13 174 13 165Z";

fn mouse(ui: &Ui, m: &Mouse, now: f64, r: Rect) {
    let tint = ui::here(ui.ctx()).tint;
    let k = r.width() / MOUSE.x;
    let color = |i: usize| {
        let b = &m.buttons[i];
        if b.fault_at.is_some_and(|f| now - f < 0.4) { P.bad } else if b.down { P.corona } else if b.faults > 0 { P.card.lerp_to_gamma(P.bad, 0.4) } else if b.count > 0 { P.card.lerp_to_gamma(tint, 0.4) } else { P.card }
    };
    art(ui, "mouse", MOUSE, &filled(BODY), r, P.raised);
    for (i, name, line, d) in [(0, "ml", "ml-line", LEFT), (1, "mr", "mr-line", RIGHT), (4, "mf", "mf-line", FORWARD), (3, "mb", "mb-line", BACK)] {
        art(ui, name, MOUSE, &filled(d), r, color(i));
        art(ui, line, MOUSE, &outline(d), r, if m.buttons[i].count > 0 { tint.gamma_multiply(0.8) } else { P.line_strong });
    }
    art(ui, "mouse-line", MOUSE, &outline(BODY), r, P.line_strong);
    let p = ui.painter();
    // the wheel: its grooves run with it
    let w = Rect::from_center_size(r.min + vec2(84.0, 72.0) * k, vec2(18.0, 46.0) * k);
    p.rect_filled(w.expand(4.0 * k), 12.0 * k, P.bg);
    p.rect(w, 8.0 * k, color(2), Stroke::new(1.2, if m.buttons[2].count > 0 { tint } else { P.line_strong }), StrokeKind::Inside);
    let step = 9.0 * k;
    let turned = m.wheel[1] as f32 - m.wheel[0] as f32;
    let shift = motion::to(ui.ctx(), ui.scope_id().with("wheel"), turned, motion::FAST) * step * 0.5;
    for n in 0..6 {
        let y = w.top() + (n as f32 * step + shift).rem_euclid(w.height());
        if y > w.top() + 5.0 * k && y < w.bottom() - 5.0 * k {
            p.hline(w.x_range().shrink(4.0 * k), y, Stroke::new(1.4, if m.buttons[2].down { P.ink } else { P.faint }));
        }
    }
    if let Some((up, at)) = m.last_turn {
        let light = 1.0 - ((now - at) / 0.45).clamp(0.0, 1.0) as f32;
        let y = if up { w.top() - 13.0 * k } else { w.bottom() + 13.0 * k };
        ui::chevron(ui, pos2(w.center().x, y), if up { -1.0 } else { 1.0 }, P.corona.gamma_multiply(light));
    }
}

/// How many times a second the mouse says where it is: the number, the steps of the makers and the last seconds.
fn speed(ui: &Ui, t: &I18n, m: &Mouse, now: f64, r: Rect, resp: &egui::Response) {
    let tint = ui::here(ui.ctx()).tint;
    let hz = m.rate.at(now);
    let best = m.rate.best;
    let p = ui.painter();
    let x = r.left() + 20.0;
    p.text(pos2(x, r.top() + 16.0), Align2::LEFT_TOP, t.tx("Respostas por segundo", "Reports per second"), theme::semibold(13.5), P.strong);
    let shown = hz.or(best).map(|h| standard(h).unwrap_or(h.round() as u32));
    let text = shown.map_or("--".into(), |h| h.to_string());
    let g = ui::text_in(ui, &text, theme::display(44.0), if hz.is_some() || best.is_none() { P.strong } else { P.soft }, 220.0, 1);
    let w = g.size().x;
    p.galley(pos2(x, r.top() + 36.0), g, P.strong);
    p.text(pos2(x + w + 8.0, r.top() + 80.0), Align2::LEFT_BOTTOM, "Hz", theme::medium(15.0), P.soft);
    let note = match (hz, best) {
        (Some(h), _) => format!("{} ms", t.num(1000.0 / f64::from(h), 2)),
        (None, Some(b)) => format!("{} {} Hz", t.tx("máximo", "highest"), standard(b).unwrap_or(b.round() as u32)),
        _ => t.tx("Mexa o mouse rápido, em círculos", "Move the mouse fast, in circles").into(),
    };
    p.text(pos2(r.right() - 20.0, r.top() + 18.0), Align2::RIGHT_TOP, &note, FontId::proportional(12.5), P.soft);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: {text} Hz. {note}", t.tx("Respostas por segundo", "Reports per second"))));
    // where it is among the ones that are sold
    let steps = [125, 250, 500, 1000, 2000, 4000, 8000];
    let track = Rect::from_min_size(pos2(x, r.top() + 104.0), vec2(r.width() - 40.0, 6.0));
    let cell = track.width() / steps.len() as f32;
    let place = |h: f32| ((h / 125.0).log2() + 0.5).clamp(0.0, steps.len() as f32) / steps.len() as f32;
    p.rect_filled(track, 3.0, P.line);
    if let Some(h) = hz.or(best) {
        p.rect_filled(track.with_max_x(track.left() + track.width() * place(h)), 3.0, if hz.is_some() { tint } else { tint.gamma_multiply(0.45) });
    }
    for (i, s) in steps.iter().enumerate() {
        let c = pos2(track.left() + cell * (i as f32 + 0.5), track.center().y);
        let mine = shown == Some(*s);
        p.circle(c, if mine { 6.5 } else { 4.0 }, if mine { P.corona } else { P.card }, Stroke::new(1.5, if mine { P.corona } else { P.line_strong }));
        p.text(c + vec2(0.0, 13.0), Align2::CENTER_TOP, s, theme::mono(11.0), if mine { P.strong } else { P.muted });
    }
    let area = Rect::from_min_max(pos2(x, r.top() + 158.0), pos2(r.right() - 20.0, r.bottom() - 18.0));
    let line = chart::Line { samples: m.line.iter().copied().collect(), tint };
    if line.samples.iter().any(|s| s.1.is_some()) {
        chart::paint(ui, area, resp, t, &chart::Look { now, seconds: 10.0, least: Some(150.0), limit: None, axis: false, say: &|v| format!("{v:.0} Hz") }, &[line]);
    } else {
        p.rect_stroke(area, 8.0, Stroke::new(1.0, P.line), StrokeKind::Inside);
        ui::icon_at(ui, "Mouse", area.center(), 26.0, P.line_strong);
    }
}

impl dh_core::Page for Page {
    fn hidden(&mut self, _: &mut Cx) {
        (self.pads, self.ear) = (None, None);
    }
    fn open_tab(&mut self, tab: &str) {
        self.tab = match tab.split(':').next().unwrap_or_default() {
            "keyboard" => Tab::Keyboard,
            "mouse" => Tab::Mouse,
            _ => Tab::Pad,
        };
        #[cfg(debug_assertions)]
        if tab.ends_with(":demo") {
            self.posed = true;
            self.chosen = tab.starts_with("sony").then(|| Id::Device("d".into()));
            demo::fill(self);
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let mut clear = false;
        ui::head(ui, t, |ui| clear = ui::act(ui, "RotateCcw", t.tx("Recomeçar", "Start again"), true).clicked());
        if clear {
            self.pads.iter().for_each(Reader::clear);
            if let Some((_, Ok(e))) = &self.ear {
                e.with(|s| *s = Default::default());
            }
        }
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Pad, "Gamepad2", t.tx("Controle", "Controller")), (Tab::Keyboard, "Keyboard", t.tx("Teclado", "Keyboard")), (Tab::Mouse, "Mouse", "Mouse")]);
        if self.tab != Tab::Pad {
            self.pads = None;
        }
        match self.tab {
            Tab::Pad => {
                self.ear = None;
                self.pad_tab(ui, t);
            }
            Tab::Keyboard => self.keyboard_tab(ui, t),
            Tab::Mouse => self.mouse_tab(ui, t),
        }
    }
}

/// Devices in use, to look at the drawings where there is nobody to press them. Not in the program that is delivered.
#[cfg(any(test, debug_assertions))]
mod demo {
    use super::*;
    use crate::raw::Seen;
    pub fn pads() -> Vec<Pad> {
        [(Kind::Xbox, "Xbox", Id::Slot(0)), (Kind::PlayStation, "DualSense", Id::Device("d".into()))].map(|(kind, name, id)| {
            let mut p = Pad { id, kind, name: name.into(), now: Default::default(), sticks: Default::default(), seen: 0, pulled: [0.0; 2], battery: (kind == Kind::PlayStation).then_some((0.7, true)), rate: Default::default() };
            let mut at = 0.0;
            for n in 0..2400 {
                at += 0.004;
                p.rate.tick(at);
                let a = n as f32 * 0.02;
                let off = if n > 1200 { [vec2(0.02, 0.01), vec2(-0.09, 0.05)] } else { [Vec2::angled(a) * (1.0 + 0.05 * (a * 4.0).cos()), Vec2::angled(-a * 0.4)] };
                p.feed(at, pad::Now { keys: if n < 9 { key::UP | key::PAD_LEFT | key::LB } else { 0 }, sticks: off, triggers: [0.0, if n < 9 { 1.0 } else { 0.0 }] });
            }
            for n in 0..30 {
                at += 0.004;
                p.feed(at, pad::Now { keys: key::DOWN | key::PAD_UP | key::RB, sticks: [vec2(n as f32 * 0.02, n as f32 * 0.012), vec2(-0.09, 0.05)], triggers: [0.6, 0.1] });
            }
            p
        }).into()
    }
    pub fn seen() -> Seen {
        let mut s = Seen::default();
        for (n, c) in (2u16..0x3A).enumerate() {
            s.keys.set(c, true, n as f64 * 0.1);
            s.keys.set(c, false, n as f64 * 0.1 + 0.06);
        }
        for (down, at) in [(true, 9.0), (false, 9.06), (true, 9.068)] {
            s.keys.set(0x20, down, at);
        }
        s.keys.set(0x1E, true, 9.0);
        s.keys.set(0x2A, true, 9.0);
        for n in 0..9000 {
            s.mouse.moved(f64::from(n) / 1000.0 - 9.0);
        }
        for (i, at) in [(0, 0.0), (0, 0.5), (1, 0.9), (4, 1.0), (0, 1.2)] {
            s.mouse.buttons[i].set(true, at, true);
            s.mouse.buttons[i].set(false, at + 0.07, true);
        }
        s.mouse.buttons[0].set(true, 1.285, true);
        for n in 0..7 {
            s.mouse.wheel(120, 2.0 + f64::from(n) * 0.05);
        }
        s
    }
    #[cfg(debug_assertions)]
    pub fn fill(p: &mut Page) {
        match p.tab {
            Tab::Pad => p.pads = Some(Reader::deaf(pads())),
            tab => p.ear = Some((tab, Ok(Listener::deaf(seen())))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::harness;
    use egui_kittest::kittest::Queryable as _;

    fn page(tab: Tab) -> Page {
        let mut p = Page { tab, ..Default::default() };
        p.layout = Some(Layout::Abnt2);
        p.pads = Some(Reader::deaf(demo::pads()));
        p.ear = Some((tab, Ok(Listener::deaf(demo::seen()))));
        p
    }
    #[test]
    fn what_the_drawings_say() {
        let mut h = harness(page(Tab::Pad));
        h.run_steps(3);
        assert!(h.query_by_label_contains("Desenho do controle Xbox").is_some());
        assert!(h.query_by_label("Normal").is_some() && h.query_by_label("Desvio leve").is_some());
        h.get_by_label("2  DualSense").click();
        h.run_steps(3);
        assert!(h.query_by_label_contains("Desenho do controle DualSense").is_some());
        let mut h = harness(page(Tab::Mouse));
        h.run_steps(3);
        assert!(h.query_by_label_contains("1 clique falso em 15 ms").is_some());
    }
    /// Tab, arrows and Space belong to the keyboard being tested: nothing on the page moves or is pressed.
    #[test]
    fn the_keys_do_not_work_the_page() {
        let mut h = harness(page(Tab::Keyboard));
        h.run_steps(3);
        for k in [egui::Key::Tab, egui::Key::Tab, egui::Key::Space, egui::Key::Enter, egui::Key::ArrowDown, egui::Key::Escape] {
            h.key_press(k);
            h.run_steps(1);
        }
        assert_eq!(h.state().tab, Tab::Keyboard);
        assert!(h.query_by_label_contains("Repetidas sozinhas: 1. D: 8 ms").is_some());
        assert!(h.query_by_label_contains("Juntas agora: 3").is_some());
        h.get_by_label("Recomeçar").click();
        h.run_steps(3);
        assert!(h.query_by_label_contains("Repetidas sozinhas: 0").is_some());
    }
}
