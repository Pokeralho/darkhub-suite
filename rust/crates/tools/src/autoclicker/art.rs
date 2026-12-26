//! What this page draws: the mouse, the monitors with the points on them, the record button and the trace of a macro.
use crate::clicker::{Button, Point, Trace};
use dh_core::i18n::I18n;
use dh_core::sys::Screen;
use dh_core::theme::{self, P};
use dh_core::{motion, ui};
use eframe::egui::epaint::{PathShape, PathStroke};
use eframe::egui::{Align, Align2, Color32, CursorIcon, FontId, Layout, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, lerp, pos2, vec2};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

const BODY: Vec2 = vec2(114.0, 180.0);

/// The outline of the mouse from above, `inset` points inside it. `a` goes clockwise from the right.
fn outline(a: f32, inset: f32) -> Vec2 {
    let half = BODY / 2.0 - Vec2::splat(inset);
    let round = |v: f32| v.signum() * v.abs().powf(0.80);
    let (x, y) = (half.x * round(a.cos()), half.y * round(a.sin()));
    vec2(x * (1.0 - 0.07 * (-((y / BODY.y - 0.05) / 0.17).powi(2)).exp()), y) // the waist, where the fingers hold it
}
/// The left button, or the right one (`side` 1), clockwise.
fn key(side: f32) -> Vec<Vec2> {
    const LOW: f32 = -10.0;
    let mut v: Vec<Vec2> = (0..=44).map(|i| outline(PI + FRAC_PI_2 * i as f32 / 44.0, 5.0)).filter(|p| p.y < LOW && p.x < -3.0).collect();
    v.insert(0, vec2(v[0].x, LOW));
    v.extend([vec2(-3.0, 5.0 - BODY.y / 2.0), vec2(-3.0, LOW + 7.0)]);
    if side > 0.0 {
        v.reverse();
    }
    v.into_iter().map(|p| vec2(p.x * -side, p.y)).collect()
}
fn solid(c: Pos2, v: impl IntoIterator<Item = Vec2>, fill: Color32, line: Color32) -> Shape {
    Shape::Path(PathShape { points: v.into_iter().map(|p| c + p).collect(), closed: true, fill, stroke: PathStroke::new(1.0, line) })
}

/// The button that clicks, chosen on the mouse itself or by its word. The needles around it are lit as far as `speed` (0..1).
pub fn mouse(ui: &mut Ui, t: &I18n, r: Rect, now: &mut Button, speed: f32, live: bool) {
    const DISC: f32 = 102.0;
    let c = r.center() + vec2(0.0, 10.0);
    let (ctx, tint, id) = (ui.ctx().clone(), ui::here(ui.ctx()).tint, ui.scope_id().with("mouse"));
    let speed = motion::to(&ctx, id.with("speed"), speed, motion::SLOW);
    let time = if live { ui.input(|i| i.time) as f32 } else { 0.0 };
    ui::glow(ui, r.shrink(1.0), c, 210.0, tint, 0.11);
    ui::engraving(ui.painter(), c, DISC + 5.0, DISC + 21.0, 140, tint.gamma_multiply(0.6), |at| {
        let turn = ((at - c).angle() + FRAC_PI_2).rem_euclid(TAU) / TAU;
        let wave = if live { 0.35 * (0.5 + 0.5 * (TAU * (3.0 * turn - 0.6 * time)).sin()) } else { 0.0 };
        if turn <= speed { 1.0 - wave } else { 0.15 }
    });
    // the words, each with a line that ends on its button. x: where the word begins, counted from the middle
    let words = [
        (Button::Double, t.tx("Duplo", "Double"), vec2(-60.0, -122.0), vec![vec2(-46.0, -122.0), vec2(-21.0, -66.0)]),
        (Button::Left, t.tx("Esquerdo", "Left"), vec2(-122.0, -40.0), vec![vec2(-30.0, -40.0)]),
        (Button::Middle, t.tx("Meio", "Middle"), vec2(60.0, -122.0), vec![vec2(44.0, -122.0), vec2(2.0, -69.0)]),
        (Button::Right, t.tx("Direito", "Right"), vec2(122.0, -40.0), vec![vec2(30.0, -40.0)]),
    ];
    let mut hot = [0.0f32; 4];
    for (n, (b, word, at, _)) in words.iter().enumerate() {
        let (at, tall) = (c + *at, vec2(0.0, 16.0));
        let (place, side) = if at.x < c.x { (Rect::from_min_max(pos2(r.left() + 8.0, at.y) - tall, at + tall), Align::Max) } else { (Rect::from_min_max(at - tall, pos2(r.right() - 8.0, at.y) + tall), Align::Min) };
        let layout = if side == Align::Max { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
        let w = ui::choice(&mut ui.new_child(UiBuilder::new().id_salt(("word", n)).max_rect(place).layout(layout)), now, *b, *word);
        hot[n] = motion::on(&ctx, id.with(("word", n)), w.hovered() || w.has_focus(), motion::FAST);
    }
    let area = |x: f32, y: f32, w: f32, h: f32| Rect::from_center_size(c + vec2(x, y), vec2(w, h));
    let mut down = [0.0f32; 4];
    for (n, b, at) in [(1, Button::Left, area(-34.0, -49.0, 44.0, 84.0)), (3, Button::Right, area(34.0, -49.0, 44.0, 84.0)), (2, Button::Middle, area(0.0, -48.0, 24.0, 64.0))] {
        let a = ui.interact(at, id.with(("part", n)), Sense::CLICK).on_hover_cursor(CursorIcon::PointingHand); // the words are the stops of the Tab key
        a.widget_info(|| WidgetInfo::labeled(Role::Button, true, words[n].1));
        ctx.accesskit_node_builder(a.id, |x| x.set_selected(*now == b));
        hot[n] = hot[n].max(motion::on(&ctx, a.id.with("hot"), a.hovered(), motion::FAST));
        down[n] = motion::on(&ctx, a.id.with("down"), a.is_pointer_button_down_on(), motion::FAST);
        if a.double_clicked() && b == Button::Left {
            *now = Button::Double;
        } else if a.clicked() {
            *now = b;
        }
    }
    let on: [f32; 4] = std::array::from_fn(|n| motion::on(&ctx, id.with(("on", n)), *now == words[n].0, motion::BASE));
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    p.circle_filled(c, DISC, P.bg);
    ui::crescent(&p, c, DISC, 5.0, -2.2, P.corona);
    // the cable leaves through the top of the card
    let bend = |s: f32| c + vec2(7.0 * (s * PI).sin(), -84.0 - s * (c.y - r.top() - 84.0));
    for (wide, color) in [(6.0, P.bg), (4.0, P.line_strong), (1.5, P.raised)] {
        p.add(Shape::line((0..=12).map(|i| bend(i as f32 / 12.0)).collect(), Stroke::new(wide, color)));
    }
    p.add(solid(c, (0..88).map(|i| outline(TAU * i as f32 / 88.0 - FRAC_PI_2, 0.0)), P.raised, P.line_strong.lerp_to_gamma(P.faint, 0.5)));
    for (side, n) in [(-1.0, 1), (1.0, 3)] {
        let v = if n == 1 { on[0].max(on[1]) } else { on[n] };
        let near = if n == 1 { hot[0].max(hot[1]) } else { hot[n] };
        let fill = P.card.lerp_to_gamma(P.line_strong, 0.35 + 0.5 * near).lerp_to_gamma(P.corona.lerp_to_gamma(P.corona_hover, near), v);
        p.add(solid(c + vec2(0.0, 1.5 * down[n]), key(side), fill, P.line_strong.lerp_to_gamma(P.corona, v)));
    }
    if on[0] > 0.0 {
        p.text(c + vec2(-30.0, -30.0), Align2::CENTER_CENTER, "2x", theme::display(15.0), P.ink.gamma_multiply(on[0]));
    }
    // the wheel, with the eye of the house
    let at = c + vec2(0.0, -48.0 + 1.5 * down[2]);
    p.rect(Rect::from_center_size(at, vec2(24.0, 60.0)), 12, P.bg, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
    let wheel = Rect::from_center_size(at, vec2(13.0, 40.0));
    p.rect_filled(wheel, 6, P.line_strong.lerp_to_gamma(P.faint, hot[2]).lerp_to_gamma(P.corona, on[2]));
    for i in [-2.0, -1.0, 1.0, 2.0f32] {
        p.hline(wheel.shrink(3.0).x_range(), at.y + i * 6.5, Stroke::new(1.2, P.bg.gamma_multiply(0.7)));
    }
    let woke = hot[2].max(on[2]).max(f32::from(u8::from(live)));
    p.circle_filled(at, 4.6, P.bg);
    p.circle_filled(at, 2.6 + 0.6 * woke, P.faint.lerp_to_gamma(P.iris, woke));
    let mark = c + vec2(0.0, 46.0);
    ui::crescent(&p, mark, 11.0, 2.6, -2.2, P.faint);
    p.circle_filled(mark + 11.0 * Vec2::angled(0.9), 1.6, P.faint);
    for (n, (_, _, from, way)) in words.iter().enumerate() {
        let color = P.faint.lerp_to_gamma(P.soft, hot[n]).lerp_to_gamma(P.corona, on[n]);
        let line = std::iter::once(from).chain(way).map(|v| c + *v).collect::<Vec<_>>();
        let end = line[line.len() - 1];
        // over the lit button the end of the line is dark
        let bead = color.lerp_to_gamma(P.ink, if n == 0 || n == 1 { on[0].max(on[1]) } else if n == 3 { on[3] } else { 0.0 });
        p.add(Shape::line(line, Stroke::new(1.2, color)));
        p.circle_filled(end, 3.0, bead);
    }
    if live {
        let from = c + if *now == Button::Middle { vec2(0.0, -48.0) } else if *now == Button::Right { vec2(30.0, -40.0) } else { vec2(-30.0, -40.0) };
        for n in 0..3 {
            let f = (time * 0.8 + n as f32 / 3.0).fract();
            p.circle_stroke(from, 6.0 + 52.0 * f, Stroke::new(2.2 * (1.0 - f) + 0.3, P.corona.gamma_multiply(0.75 * (1.0 - f))));
        }
    }
}

/// The desktop, all monitors, on a piece of the page.
pub struct Fit {
    all: Rect,
    to: Pos2,
    k: f32,
}
impl Fit {
    pub fn new(r: Rect, screens: &[Screen], more: impl Iterator<Item = (i32, i32)>) -> Self {
        let mut all = desktop(screens);
        more.for_each(|(x, y)| all.extend_with(pos2(x as f32, y as f32)));
        let k = (r.width() / all.width()).min(r.height() / all.height());
        Self { all, to: r.center() - all.size() * k / 2.0, k }
    }
    pub fn at(&self, (x, y): (i32, i32)) -> Pos2 {
        self.to + (pos2(x as f32, y as f32) - self.all.min) * self.k
    }
    /// What is under a place of the picture; outside of it, the nearest edge.
    fn back(&self, p: Pos2) -> (i32, i32) {
        let v = self.all.clamp(self.all.min + (p - self.to) / self.k);
        (v.x.round() as i32, v.y.round() as i32)
    }
}
fn desktop(screens: &[Screen]) -> Rect {
    let all = screens.iter().fold(Rect::NOTHING, |all, s| all | Rect::from_min_max(pos2(s.at[0] as f32, s.at[1] as f32), pos2(s.at[2] as f32, s.at[3] as f32)));
    if all.is_positive() { all } else { Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0)) }
}
/// How tall the desktop is when it is `wide` points wide.
pub fn tall(screens: &[Screen], wide: f32) -> f32 {
    let d = desktop(screens);
    wide * d.height() / d.width()
}
pub fn monitors(p: &Painter, fit: &Fit, screens: &[Screen]) {
    for s in screens {
        let r = Rect::from_min_max(fit.at((s.at[0], s.at[1])), fit.at((s.at[2], s.at[3]))).shrink(1.5);
        p.rect(r, 7, P.bg, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
        let size = format!("{} × {}", s.at[2] - s.at[0], s.at[3] - s.at[1]);
        let line = |text: String| p.layout_no_wrap(text, FontId::proportional(10.5), P.muted);
        let full = line(format!("{}  {size}", s.name));
        let g = if full.size().x > r.width() - 16.0 { line(size) } else { full };
        if g.size().x < r.width() - 8.0 {
            p.galley(r.left_bottom() + vec2(9.0, -8.0 - g.size().y), g, P.muted);
        }
    }
}
/// A point with its number: the same on the monitors and in the list. `on`: it is the chosen one, 0..1.
pub fn bead(ui: &Ui, at: Pos2, n: usize, used: bool, hot: f32, on: f32) {
    let (fill, line, ink) = if used { (P.raised, ui::here(ui.ctx()).tint, P.strong) } else { (P.bg, P.faint, P.muted) };
    ui.painter().circle(at, 10.5 + hot, fill.lerp_to_gamma(P.corona, on), Stroke::new(1.5, line.lerp_to_gamma(P.corona, on)));
    ui.painter().text(at, Align2::CENTER_CENTER, n, theme::semibold(if n < 100 { 11.0 } else { 8.5 }), ink.lerp_to_gamma(P.ink, on));
}
/// Where the pointer is now, while a macro or the points play.
fn pointer(p: &Painter, at: Pos2) {
    p.circle_filled(at, 9.0, P.iris.gamma_multiply(0.25));
    p.circle_filled(at, 4.0, P.iris);
}

/// The points on the monitors, in their order. They can be dragged; the last one touched is `chosen`.
pub fn map(ui: &Ui, fit: &Fit, points: &mut [Point], chosen: &mut Option<usize>, curved: bool, now: Option<(i32, i32)>) {
    let (p, tint) = (ui.painter(), ui::here(ui.ctx()).tint);
    // the way, bent like the pointer goes
    let on: Vec<Pos2> = points.iter().filter(|q| q.enabled).map(|q| fit.at((q.x, q.y))).collect();
    for n in 0..if on.len() > 1 { on.len() } else { 0 } {
        let (a, b) = (on[n], on[(n + 1) % on.len()]);
        let (back, dist) = (n + 1 == on.len(), a.distance(b));
        let bend = if curved { (dist * 0.07).min(36.0 * fit.k) } else { 0.0 };
        let side = if n % 2 == 1 || back { bend } else { -bend };
        let mid = a.lerp(b, 0.5) + side * (b - a).normalized().rot90();
        let at = |s: f32| a.lerp(mid, s).lerp(mid.lerp(b, s), s);
        let color = tint.gamma_multiply(if back { 0.25 } else { 0.65 });
        let line: Vec<Pos2> = (0..=16).map(|i| at(i as f32 / 16.0)).collect();
        if back {
            p.extend(Shape::dashed_line(&line, Stroke::new(1.2, color), 4.0, 4.0));
        } else {
            p.add(Shape::line(line, Stroke::new(1.6, color)));
        }
        if dist > 46.0 {
            let (head, way) = (at(0.56), (at(0.58) - at(0.54)).normalized());
            p.add(Shape::convex_polygon(vec![head + 5.0 * way, head - 4.0 * way + 3.6 * way.rot90(), head - 4.0 * way - 3.6 * way.rot90()], color, Stroke::NONE));
        }
    }
    // the chosen one is on top
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by_key(|n| Some(*n) == *chosen);
    for n in order {
        let q = &mut points[n];
        let at = fit.at((q.x, q.y));
        let id = ui.scope_id().with(("point", n));
        let r = ui.interact(Rect::from_center_size(at, Vec2::splat(24.0)), id, Sense::CLICK | Sense::DRAG).on_hover_cursor(CursorIcon::Grab);
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {}", n + 1, q.label).trim_end().to_string()));
        if r.clicked() || r.drag_started() {
            *chosen = Some(n);
        }
        if let Some(m) = r.interact_pointer_pos().filter(|_| r.dragged()) {
            let grip = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || at - m));
            (q.x, q.y) = fit.back(m + grip);
        } else {
            ui.data_mut(|d| d.remove::<Vec2>(id));
        }
        let hot = motion::on(ui.ctx(), id.with("hot"), r.hovered() || r.dragged(), motion::FAST);
        let v = motion::on(ui.ctx(), id.with("on"), *chosen == Some(n), motion::BASE);
        p.circle_filled(at, 13.0 + hot, P.bg.gamma_multiply(0.7));
        bead(ui, at, n + 1, q.enabled, hot, v);
    }
    if let Some(at) = now {
        pointer(p, fit.at(at));
    }
}

/// The button that records: an eye that opens. While it records, the pupil is the way to stop.
pub fn recorder(ui: &mut Ui, on: bool, name: &str, line: &str) -> Response {
    const DISC: f32 = 66.0;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 218.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let (ctx, tint) = (ui.ctx().clone(), ui::here(ui.ctx()).tint);
    let hot = motion::on(&ctx, resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::BASE);
    let down = motion::on(&ctx, resp.id.with("down"), resp.is_pointer_button_down_on(), motion::FAST);
    let v = motion::on(&ctx, resp.id.with("on"), on, motion::SLOW);
    let time = if on { ui.input(|i| i.time) as f32 } else { 0.0 };
    let c = pos2(r.center().x, r.top() + 90.0);
    ui::glow(ui, r, c, 190.0, tint.lerp_to_gamma(P.iris, v), 0.10 + 0.10 * hot.max(v));
    let p = ui.painter();
    let breath = 0.5 + 0.5 * (time * 4.0).sin();
    ui::engraving(p, c, DISC + 5.0, DISC + 18.0 + 5.0 * hot.max(v * breath), 110, tint.lerp_to_gamma(P.iris, v).gamma_multiply(0.65), |at| 0.35 + 0.65 * hot.max(v) * (0.6 + 0.4 * ((at - c).angle() * 3.0 - time * 3.0).sin()));
    p.circle_filled(c, DISC, P.bg);
    ui::crescent(p, c, DISC, 4.5, -2.2 + time * 1.4, P.corona);
    let eye = 29.0 + 3.0 * hot + 2.0 * v * breath - 2.0 * down;
    p.circle_filled(c, eye + 5.0, P.iris.gamma_multiply(0.16));
    p.circle_filled(c, eye, P.iris.gamma_multiply(0.82 + 0.18 * hot.max(v)));
    if v < 1.0 {
        p.circle_filled(c, 10.0 * (1.0 - v) + 1.5 * hot, P.bg);
        p.circle_filled(c + vec2(-3.4, -3.4), 2.4 * (1.0 - v), P.strong);
    }
    if v > 0.0 {
        p.rect_filled(Rect::from_center_size(c, Vec2::splat(20.0 * v)), 5, P.strong);
    }
    if resp.has_focus() {
        p.circle_stroke(c, DISC + 3.0, Stroke::new(1.5, P.corona));
    }
    let words = [(name, theme::display(17.0), P.strong, 178.0), (line, FontId::proportional(12.0), P.muted, 201.0)];
    for (s, font, color, y) in words {
        let g = ui::text_in(ui, s, font, color, r.width() - 12.0, 1);
        ui.painter().galley(pos2(c.x - g.size().x / 2.0, r.top() + y - g.size().y / 2.0), g, color);
    }
    resp
}

/// The way of the pointer in a macro, with a ring where it clicked.
pub fn trace(ui: &Ui, fit: &Fit, m: &Trace, now: Option<(i32, i32)>) {
    let (p, tint) = (ui.painter(), ui::here(ui.ctx()).tint);
    let way: Vec<Pos2> = m.path.iter().map(|x| fit.at(*x)).collect();
    // it gets clearer towards the end: where it began and where it stopped can be told apart
    let parts = 12;
    for n in 0..parts {
        let (a, b) = (way.len() * n / parts, (way.len() * (n + 1) / parts + 1).min(way.len()));
        if b > a + 1 {
            p.add(Shape::line(way[a..b].to_vec(), Stroke::new(1.5, tint.gamma_multiply(0.25 + 0.6 * n as f32 / parts as f32))));
        }
    }
    for s in &m.spots {
        p.circle(fit.at(*s), 4.5, P.corona.gamma_multiply(0.25), Stroke::new(1.3, P.corona));
    }
    if let Some(at) = now {
        pointer(p, fit.at(at));
    }
}
/// When the keys and the clicks of a macro happen. `now`: 0..1 while it plays.
pub fn strip(ui: &mut Ui, t: &I18n, m: &Trace, now: Option<f32>) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    let (p, tint) = (ui.painter(), ui::here(ui.ctx()).tint);
    let track = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - 18.0));
    p.rect(track, 8, P.bg, Stroke::new(1.0, P.line), StrokeKind::Inside);
    let x = |s: f32| lerp(track.left() + 10.0..=track.right() - 10.0, s);
    let mid = track.center().y;
    p.hline(x(0.0)..=x(1.0), mid, Stroke::new(1.0, P.line_strong));
    for k in &m.key_at {
        p.vline(x(*k), mid - 5.0..=mid + 5.0, Stroke::new(1.6, tint.gamma_multiply(0.8)));
    }
    for k in &m.click_at {
        p.vline(x(*k), mid - 11.0..=mid + 11.0, Stroke::new(1.2, P.corona.gamma_multiply(0.5)));
        p.circle_filled(pos2(x(*k), mid - 11.0), 2.6, P.corona);
    }
    if let Some(s) = now {
        p.vline(x(s), track.top() + 2.0..=track.bottom() - 2.0, Stroke::new(1.5, P.iris));
        p.circle_filled(pos2(x(s), track.top() + 3.0), 3.0, P.iris);
    }
    for (at, s) in [(Align2::LEFT_BOTTOM, 0.0), (Align2::CENTER_BOTTOM, 0.5), (Align2::RIGHT_BOTTOM, 1.0)] {
        p.text(pos2(lerp(r.x_range(), s), r.bottom()), at, seconds(t, s * m.ms as f32 / 1000.0), theme::mono(10.5), P.muted);
    }
}
/// "32,4 s", "2 min 05 s".
pub fn seconds(t: &I18n, s: f32) -> String {
    if s < 59.95 { format!("{} s", t.num(f64::from(s), usize::from((s - s.round()).abs() >= 0.05))) } else { format!("{} min {:02} s", s.round() as u32 / 60, s.round() as u32 % 60) }
}
