//! Pictures that show what is wrong with a monitor, over the whole of it: dead pixels, banding, crushed blacks, uneven light, a
//! blurred cable and ghosts behind what moves. The same drawing is the small preview on the page.
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui;
use eframe::egui::{self, Align2, Color32, FontId, Key, Mesh, Painter, Rect, Shape, Stroke, Ui, Vec2, ViewportBuilder, ViewportId, pos2, vec2};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pixels,
    Bands,
    Blacks,
    Even,
    Sharp,
    Motion,
}
pub const ALL: [Kind; 6] = [Kind::Pixels, Kind::Motion, Kind::Bands, Kind::Blacks, Kind::Even, Kind::Sharp];

const SOLID: [Color32; 8] = [Color32::BLACK, Color32::WHITE, Color32::from_rgb(255, 0, 0), Color32::from_rgb(0, 255, 0), Color32::from_rgb(0, 0, 255), Color32::from_rgb(0, 255, 255), Color32::from_rgb(255, 0, 255), Color32::from_rgb(255, 255, 0)];
const GREY: [u8; 5] = [13, 26, 64, 128, 230];

impl Kind {
    pub fn name(self, t: &I18n) -> &str {
        match self {
            Kind::Pixels => t.tx("Pixels mortos", "Dead pixels"),
            Kind::Bands => t.tx("Degradê", "Gradient"),
            Kind::Blacks => t.tx("Preto e branco", "Black and white"),
            Kind::Even => t.tx("Uniformidade", "Uniformity"),
            Kind::Sharp => t.tx("Nitidez", "Sharpness"),
            Kind::Motion => t.tx("Movimento", "Motion"),
        }
    }
    /// What to look for.
    pub fn look(self, t: &I18n) -> &str {
        match self {
            Kind::Pixels => t.tx("Procure um ponto que não muda de cor.", "Look for a dot that does not change colour."),
            Kind::Bands => t.tx("Deve ser liso, sem degraus.", "It should be smooth, without steps."),
            Kind::Blacks => t.tx("Todos os quadros devem aparecer.", "Every square should be visible."),
            Kind::Even => t.tx("O cinza deve ser igual nos cantos.", "The grey should be the same in the corners."),
            Kind::Sharp => t.tx("As linhas de 1 pixel não podem virar cinza.", "Lines of 1 pixel must not turn grey."),
            Kind::Motion => t.tx("Quanto mais quadros, mais nítido o que anda.", "The more frames, the clearer what moves."),
        }
    }
    pub fn steps(self) -> usize {
        match self {
            Kind::Pixels => SOLID.len(),
            Kind::Bands | Kind::Blacks | Kind::Sharp => 2,
            Kind::Even => GREY.len(),
            Kind::Motion => 1,
        }
    }
}

/// A rectangle with a colour at each end.
fn ramp(p: &Painter, r: Rect, a: Color32, b: Color32) {
    let mut m = Mesh::default();
    for (at, c) in [(r.left_top(), a), (r.right_top(), b), (r.left_bottom(), a), (r.right_bottom(), b)] {
        m.colored_vertex(at, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 2, 3);
    p.add(Shape::mesh(m));
}
fn cells(r: Rect, cols: usize, rows: usize) -> impl Iterator<Item = (usize, Rect)> {
    let s = vec2(r.width() / cols as f32, r.height() / rows as f32);
    (0..cols * rows).map(move |i| (i, Rect::from_min_size(r.min + vec2((i % cols) as f32 * s.x, (i / cols) as f32 * s.y), s)))
}

/// Where the shape of a lane is `at` seconds after the start, when its picture changes `hz` times a second.
fn place(at: f64, hz: f64, across: f32) -> f32 {
    let at = if hz > 0.0 { (at * hz).floor() / hz } else { at };
    (at * f64::from(across) / 2.6 % f64::from(across)) as f32
}
/// `at`: the time of this frame. `hz`: what the full lane gets.
fn motion(p: &Painter, r: Rect, at: f64, hz: Option<f64>, small: bool) {
    p.rect_filled(r, 0.0, Color32::from_gray(26));
    let count = if small { 3 } else { 4 };
    for (n, lane) in cells(r, 1, count) {
        let part = f64::from(1u32 << n);
        let mid = lane.center().y;
        if n > 0 {
            p.hline(r.x_range(), lane.top(), Stroke::new(1.0, Color32::from_gray(48)));
        }
        let size = lane.height() * 0.30;
        let x = r.left() + place(at, hz.unwrap_or(0.0) / part, r.width());
        // it leaves on one side while it comes in on the other
        for x in [x, x - r.width()] {
            for k in 0..4 {
                let bar = Rect::from_center_size(pos2(x - size * (1.9 + 0.45 * k as f32), mid), vec2(size * 0.14, size * 1.7));
                p.rect_filled(bar, 0.0, P.corona.gamma_multiply(1.0 - 0.2 * k as f32));
            }
            p.circle_filled(pos2(x, mid), size, P.corona);
            p.circle_filled(pos2(x + size * 0.16, mid - size * 0.12), size * 0.78, Color32::from_gray(26));
            p.circle_filled(pos2(x + size * 0.16, mid - size * 0.12), size * 0.26, P.iris);
        }
        if !small {
            let s = hz.map_or("--".into(), |h| format!("{:.0}", h / part));
            let g = p.layout_no_wrap(s, theme::display(30.0), P.strong);
            let at = lane.left_top() + vec2(24.0, 14.0);
            let wide = g.size().x;
            p.galley(at, g, P.strong);
            p.text(at + vec2(wide + 8.0, 13.0), Align2::LEFT_TOP, "fps", FontId::proportional(14.0), P.soft);
        }
    }
}
/// Lines of one pixel: `px` is the size of one.
fn stripes(p: &Painter, r: Rect, px: f32, gap: u32, way: u8, ink: Color32, paper: Color32) {
    let snap = |v: f32| (v / px).round() * px;
    let r = Rect::from_min_max(pos2(snap(r.left()), snap(r.top())), pos2(snap(r.right()), snap(r.bottom())));
    p.rect_filled(r, 0.0, paper);
    let mut m = Mesh::default();
    let step = px * (gap + 1) as f32;
    let (across, down) = ((r.width() / step) as u32, (r.height() / step) as u32);
    let mut dot = |x: f32, y: f32, w: f32, h: f32| m.add_colored_rect(Rect::from_min_size(r.min + vec2(x, y), vec2(w, h)), ink);
    match way {
        0 => (0..across).for_each(|i| dot(i as f32 * step, 0.0, px, r.height())),
        1 => (0..down).for_each(|i| dot(0.0, i as f32 * step, r.width(), px)),
        _ => (0..down * 2).for_each(|y| (0..across).for_each(|x| dot((x as f32 + if y % 2 == 0 { 0.0 } else { 0.5 }) * step, y as f32 * step / 2.0, px, px))),
    }
    p.add(Shape::mesh(m));
}
fn sharp(p: &Painter, r: Rect, step: usize, small: bool, t: &I18n) {
    let (ink, paper) = if step == 0 { (Color32::BLACK, Color32::WHITE) } else { (Color32::WHITE, Color32::BLACK) };
    p.rect_filled(r, 0.0, paper);
    let px = 1.0 / p.pixels_per_point();
    if small {
        for (n, c) in cells(r.shrink2(vec2(8.0, 10.0)), 3, 1) {
            stripes(p, c.shrink(5.0), px * 2.0, 1, n as u8, ink, paper);
        }
        return;
    }
    let (left, right) = r.shrink2(vec2(r.width() * 0.08, r.height() * 0.12)).split_left_right_at_fraction(0.5);
    let line = t.tx("O rato roeu a roupa do rei de Roma  0123456789", "The quick brown fox jumps over the lazy dog  0123456789");
    let mut y = left.top();
    for size in [8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 17.0, 21.0, 27.0] {
        let g = p.layout(line.into(), FontId::proportional(size), ink, left.width() - 30.0);
        let tall = g.size().y;
        if y + tall > left.bottom() {
            break;
        }
        p.galley(pos2(left.left(), y), g, ink);
        y += tall + size * 0.9;
    }
    for (n, c) in cells(right, 3, 3) {
        stripes(p, c.shrink(12.0), px, [1, 2, 3][n / 3], (n % 3) as u8, ink, paper);
    }
}

/// One of the pictures. `small`: the preview on the page.
pub fn paint(p: &Painter, r: Rect, kind: Kind, step: usize, small: bool, at: f64, hz: Option<f64>, t: &I18n) {
    match kind {
        Kind::Pixels if small => {
            for (i, c) in cells(r, SOLID.len(), 1) {
                p.rect_filled(c, 0.0, SOLID[(i + 1) % SOLID.len()]);
            }
            // the one that does not change
            let c = r.lerp_inside(vec2(0.44, 0.45));
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(4.0)), 0.0, Color32::BLACK);
            p.circle_stroke(c, 10.0, Stroke::new(2.0, Color32::BLACK));
        }
        Kind::Pixels => _ = p.rect_filled(r, 0.0, SOLID[step % SOLID.len()]),
        Kind::Bands => {
            let dark = step == 1;
            let top = if dark { 64 } else { 255 };
            let ends = [Color32::from_gray(top), Color32::from_rgb(top, 0, 0), Color32::from_rgb(0, top, 0), Color32::from_rgb(0, 0, top)];
            for (i, c) in cells(r, 1, 4) {
                ramp(p, c, Color32::BLACK, ends[i]);
            }
        }
        Kind::Blacks => {
            let white = step == 1;
            p.rect_filled(r, 0.0, if white { Color32::WHITE } else { Color32::BLACK });
            let (cols, rows) = if small { (5, 1) } else { (5, 3) };
            for (i, c) in cells(r.shrink2(r.size() * if small { 0.04 } else { 0.08 }), cols, rows) {
                // small: far apart, or the preview would look empty
                let v = if small { 14 + 18 * i } else { [1, 2, 3, 4, 5, 6, 8, 10, 12, 14, 16, 18, 20, 22, 25][i] } as u8;
                let c = Rect::from_center_size(c.center(), Vec2::splat(c.width().min(c.height()) * 0.72));
                p.rect_filled(c, 0.0, Color32::from_gray(if white { 255 - v } else { v }));
                if !small {
                    p.text(c.center_bottom() + vec2(0.0, 6.0), Align2::CENTER_TOP, v, theme::mono(12.0), Color32::from_gray(if white { 170 } else { 80 }));
                }
            }
        }
        Kind::Even => {
            let g = GREY[if small { 3 } else { step % GREY.len() }];
            p.rect_filled(r, 0.0, Color32::from_gray(g));
            if small {
                // a corner that is lighter than it should be
                for (n, k) in [(1.0, 10), (0.7, 14), (0.4, 18)] {
                    p.with_clip_rect(r.intersect(p.clip_rect())).circle_filled(r.right_bottom(), r.height() * 0.75 * n, Color32::from_gray(g + k));
                }
            }
        }
        Kind::Sharp => sharp(p, r, step, small, t),
        Kind::Motion => motion(p, r, at, hz, small),
    }
}

/// How many pictures a second really came out, from the times of the last ones.
#[derive(Default)]
pub struct Meter(VecDeque<f64>);
impl Meter {
    pub fn tick(&mut self, at: f64) {
        // a pause (the window opened, Windows was busy) says nothing about the speed
        if self.0.back().is_some_and(|l| at - l > 0.25) {
            self.0.clear();
        }
        self.0.push_back(at);
        while self.0.front().is_some_and(|f| at - f > 1.0) {
            self.0.pop_front();
        }
    }
    pub fn rate(&self) -> Option<f64> {
        let (a, b) = (self.0.front()?, self.0.back()?);
        (self.0.len() > 10 && b - a > 0.2).then(|| (self.0.len() - 1) as f64 / (b - a))
    }
}

struct Open {
    kind: Kind,
    monitor: usize,
    /// What Windows says of this monitor.
    hz: u32,
    step: usize,
    since: Instant,
    /// The hint hides while nothing moves.
    moved: Instant,
    focused: bool,
    meter: Meter,
    close: bool,
}
/// The test that is open, if any.
#[derive(Clone, Default)]
pub struct Proof(Arc<Mutex<Option<Open>>>);
/// Whoever forgets it open does not burn the screen in.
const MOST: Duration = Duration::from_secs(600);
/// Without the keyboard for this long at the start, Esc would not work: it closes.
const FIRST: Duration = Duration::from_secs(3);

fn lock(p: &Proof) -> MutexGuard<'_, Option<Open>> {
    p.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
impl Open {
    fn new(kind: Kind, monitor: usize, hz: u32) -> Self {
        Self { kind, monitor, hz, step: 0, since: Instant::now(), moved: Instant::now(), focused: false, meter: Meter::default(), close: false }
    }
    /// Esc and a click end it, and so does going to another window; the arrows, space and the wheel change the picture.
    fn input(&mut self, ui: &Ui) {
        let (end, by, moved, focused) = ui.input(|i| {
            let hit = |k: &[Key]| k.iter().any(|k| i.key_pressed(*k));
            let wheel: f32 = i.events.iter().map(|e| if let egui::Event::MouseWheel { delta, .. } = e { delta.y } else { 0.0 }).sum();
            let on = i32::from(hit(&[Key::ArrowRight, Key::ArrowDown, Key::Space]) || wheel < 0.0) - i32::from(hit(&[Key::ArrowLeft, Key::ArrowUp]) || wheel > 0.0);
            (hit(&[Key::Escape]) || i.pointer.any_pressed() || i.viewport().close_requested(), on, i.pointer.delta() != Vec2::ZERO, i.focused)
        });
        let steps = self.kind.steps() as i32;
        self.step = (self.step as i32 + by).rem_euclid(steps) as usize;
        if moved || by != 0 {
            self.moved = Instant::now();
        }
        let lost = !focused && (self.focused || self.since.elapsed() > FIRST);
        self.focused |= focused;
        // the click that opened it may still be going up
        self.close |= end && self.since.elapsed() > Duration::from_millis(250) || lost || self.since.elapsed() > MOST;
    }
    fn draw(&mut self, ui: &mut Ui, t: &I18n) {
        let r = ui.ctx().content_rect();
        let at = self.since.elapsed().as_secs_f64();
        self.meter.tick(at);
        // the lanes go by the rate of the monitor; the number is what came out
        let hz = self.meter.rate();
        paint(ui.painter(), r, self.kind, self.step, false, at, hz.map(|h| if h.round() as u32 + 3 >= self.hz { f64::from(self.hz) } else { h }), t);
        if self.kind == Kind::Motion {
            ui.ctx().request_repaint();
            if let Some(h) = hz {
                let s = format!("{} fps  ·  {} Hz", t.num(h, 1), self.hz);
                ui.painter().text(r.right_top() + vec2(-24.0, 20.0), Align2::RIGHT_TOP, s, theme::mono(15.0), P.text);
            }
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        let still = self.moved.elapsed().as_secs_f32();
        let fade = (1.0 - (still - 3.0) / 0.4).clamp(0.0, 1.0);
        ui.ctx().set_cursor_icon(if fade > 0.0 { egui::CursorIcon::Default } else { egui::CursorIcon::None });
        if fade > 0.0 {
            hint(ui, r, self.kind, self.step, fade, t);
        }
    }
}
fn hint(ui: &Ui, r: Rect, kind: Kind, step: usize, fade: f32, t: &I18n) {
    let p = ui.painter();
    let mut parts = vec![(kind.look(t).to_string(), theme::medium(13.5), P.strong)];
    let keys = if kind.steps() > 1 { t.tx("Setas trocam", "Arrows change it") } else { "" };
    if !keys.is_empty() {
        parts.push((format!("{keys}  {}/{}", step + 1, kind.steps()), FontId::proportional(13.0), P.soft));
    }
    parts.push((t.tx("Esc ou clique fecha", "Esc or a click closes").into(), FontId::proportional(13.0), P.soft));
    let l: Vec<_> = parts.into_iter().map(|(s, f, c)| p.layout_no_wrap(s, f, c.gamma_multiply(fade))).collect();
    let wide: f32 = l.iter().map(|g| g.size().x + 28.0).sum::<f32>() + 8.0;
    let at = Rect::from_center_size(pos2(r.center().x, r.bottom() - 56.0), vec2(wide, 42.0));
    p.rect(at, 12.0, P.panel.gamma_multiply(fade), Stroke::new(1.0, P.line_strong.gamma_multiply(fade)), egui::StrokeKind::Inside);
    let mut x = at.left() + 18.0;
    for g in l {
        let w = g.size().x;
        p.galley(pos2(x, at.center().y - g.size().y / 2.0), g, P.text);
        x += w + 28.0;
    }
}

impl Proof {
    pub fn open(&self, kind: Kind, monitor: usize, hz: u32) {
        *lock(self) = Some(Open::new(kind, monitor, hz));
    }
    pub fn close(&self) {
        *lock(self) = None;
    }
    /// On every frame of the page. Its window is there only while this is called: the page changes or breaks, and it closes.
    pub fn show(&self, ctx: &egui::Context, t: &I18n) {
        let Some(monitor) = lock(self).as_ref().filter(|o| !o.close).map(|o| o.monitor) else {
            return self.close();
        };
        let id = ViewportId::from_hash_of("dh-screen-test");
        let look = ViewportBuilder::default().with_title("DarkHub").with_monitor(monitor).with_decorations(false).with_taskbar(false).with_active(true).with_drag_and_drop(false);
        // its own window, drawn at the speed of its own monitor and not at the one of DarkHub
        let (me, t) = (self.clone(), t.clone());
        ctx.show_viewport_deferred(id, look, move |ui, _| {
            let mut g = lock(&me);
            let Some(o) = g.as_mut() else { return };
            o.input(ui);
            if o.close {
                // it is DarkHub that takes the window away, and Windows gives it no frame while the one of the motion asks for
                // more: out of sight and still, it lets go
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(false));
                return ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
            o.draw(ui, &t);
        });
        // also when no frame of its own comes: a driver that hangs, a monitor that was unplugged
        ctx.request_repaint_after(Duration::from_secs(1));
        if let Some(o) = lock(self).as_mut() {
            o.close |= !o.focused && o.since.elapsed() > FIRST * 2 || o.since.elapsed() > MOST;
        }
    }
}

/// A test on the page: a small monitor that already shows it.
pub fn tile(ui: &mut Ui, kind: Kind, t: &I18n) -> egui::Response {
    dh_core::motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 138.0), egui::Sense::click());
        let (name, look) = (kind.name(t), kind.look(t));
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}. {look}")));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let hot = ui::surface(ui, r, &resp, ui::here(ui.ctx()).tint, false);
        let pic = Rect::from_min_max(r.min + Vec2::splat(9.0), pos2(r.right() - 9.0, r.bottom() - 34.0));
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(pic));
        // it moves while the mouse is on it
        let live = kind == Kind::Motion && resp.hovered();
        let at = if live { ui.input(|i| i.time) } else { 1.45 };
        if live {
            ui.ctx().request_repaint();
        }
        paint(&p, pic, kind, 0, true, at, live.then_some(60.0), t);
        ui.painter().rect_stroke(pic, 0.0, Stroke::new(1.0, P.line_strong), egui::StrokeKind::Inside);
        let g = ui::text_in(ui, name, theme::medium(12.5), P.text.lerp_to_gamma(P.strong, hot), r.width() - 44.0, 1);
        ui.painter().galley(pos2(r.left() + 13.0, r.bottom() - 17.0 - g.size().y / 2.0), g, P.text);
        ui::icon_at(ui, "Expand", pos2(r.right() - 19.0, r.bottom() - 17.0), 13.0, P.faint.lerp_to_gamma(P.strong, hot));
        resp.on_hover_text(look)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frames_are_counted_and_lanes_move_in_their_own_steps() {
        let mut m = Meter::default();
        assert_eq!(m.rate(), None);
        for n in 0..200 {
            m.tick(f64::from(n) / 144.0);
        }
        assert!((m.rate().unwrap() - 144.0).abs() < 0.5);
        m.tick(9.0); // it was hidden for a while
        assert_eq!(m.rate(), None);
        // at a quarter of the rate four frames show the same picture
        let at = |n: u32, hz: f64| place(f64::from(n) / 144.0 + 1e-6, hz, 1920.0);
        assert!((0..4).all(|n| at(n, 36.0) == at(0, 36.0)) && at(4, 36.0) > at(3, 36.0));
        assert!((1..8).all(|n| at(n, 144.0) > at(n - 1, 144.0)));
        assert!((0..999).all(|n| (0.0..1920.0).contains(&at(n, 72.0))));
    }
    /// Embedded in the window of the test, as egui does without a window system.
    #[test]
    fn every_way_out_closes_it() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let mut h = egui_kittest::Harness::builder().with_size(vec2(900.0, 600.0)).build_ui_state(move |ui, o: &mut Open| {
            if ui.ctx().cumulative_pass_nr() < 1 {
                return theme::install(ui.ctx());
            }
            o.input(ui);
            o.draw(ui, &t);
        }, Open::new(Kind::Pixels, 0, 60));
        let fresh = |k| Open { since: Instant::now() - Duration::from_secs(1), ..Open::new(k, 0, 60) };
        h.run_steps(2);
        for k in ALL {
            *h.state_mut() = fresh(k);
            for _ in 0..k.steps() {
                h.key_press(Key::ArrowRight);
                h.run_steps(1);
            }
            assert_eq!((h.state().step, h.state().close), (0, false), "{k:?}: round and round");
            h.key_press(Key::Escape);
            h.run_steps(1);
            assert!(h.state().close);
        }
        *h.state_mut() = fresh(Kind::Even);
        h.event(egui::Event::PointerButton { pos: egui::pos2(9.0, 9.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.run_steps(1);
        assert!(h.state().close);
        // forgotten
        *h.state_mut() = Open { since: Instant::now() - MOST, ..Open::new(Kind::Even, 0, 60) };
        h.run_steps(1);
        assert!(h.state().close);
        // another window took the keyboard
        *h.state_mut() = Open { focused: true, ..fresh(Kind::Even) };
        h.input_mut().focused = false;
        h.run_steps(1);
        assert!(h.state().close);
    }
}
