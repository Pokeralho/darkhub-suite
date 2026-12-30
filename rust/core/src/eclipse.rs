//! The eclipse with an iris behind it: the picture of DarkHub. The home page has it as a gauge; the installer and the first
//! opening have it alone, in the same place, so that one becomes the other.
use crate::{motion, theme::P, ui};
use eframe::egui::{self, Painter, Pos2, Rect, Ui, Vec2, pos2, vec2};

pub struct Eye {
    /// Radius of the dark side.
    pub pupil: f32,
    /// How far the bead went round from the top, 0..1.
    pub turn: f32,
    /// How far the iris is open, 0..1.
    pub open: f32,
    /// 0 asleep, 1 red.
    pub woke: f32,
    /// How much the needles move, 0..1: something is being done.
    pub alive: f32,
}

/// `light` says how strong the engraving is at a point.
pub fn eye(ui: &Ui, card: Rect, c: Pos2, e: &Eye, light: impl Fn(Pos2) -> f32) -> Painter {
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(card));
    let (r, k, turn) = (e.pupil, e.pupil / 66.0, std::f32::consts::TAU * e.turn);
    let ink = P.corona.gamma_multiply(0.34).lerp_to_gamma(P.iris.gamma_multiply(0.92), e.woke);
    ui::glow(ui, card, c, 330.0 * k, P.corona.lerp_to_gamma(P.iris, e.woke), 0.10 + 0.08 * e.woke);
    let (from, to) = (r + 14.0 * k, r + (54.0 + 150.0 * e.open) * k);
    if e.alive > 0.0 {
        // light goes round and runs outwards, and each needle grows and shrinks at its own time
        let t = ui.input(|i| i.time) as f32;
        let wave = |q: Pos2| {
            let (a, away) = ((q - c).angle(), (q.distance(c) - from) / (to - from).max(1.0));
            let round = (0.5 + 0.5 * (a - t * 2.1).cos()).powi(2);
            let run = 0.5 + 0.5 * (5.0 * a + 9.0 * away - t * 4.0).sin();
            1.0 - e.alive * (0.86 - 0.66 * round - 0.30 * run)
        };
        let reach = |i: u32| 1.0 + e.alive * 0.24 * (t * (1.3 + (i * 7 % 11) as f32 * 0.12) + (i * 13 % 63) as f32 * 0.1).sin();
        ui::engraving_to(&p, c, from, to, 250, ink.lerp_to_gamma(P.corona.gamma_multiply(0.95).lerp_to_gamma(P.iris, e.woke), e.alive), |q| light(q) * wave(q), reach);
    } else {
        ui::engraving(&p, c, from, to, 250, ink, light);
    }
    p.circle_filled(c, r + 9.0 * k, P.bg);
    ui::crescent(&p, c, r + 6.0 * k, 7.5 * k, turn + std::f32::consts::FRAC_PI_2, P.corona);
    let bead = c + (r + 4.0 * k) * Vec2::angled(turn - std::f32::consts::FRAC_PI_2);
    p.circle_filled(bead, 9.5 * k, P.bg);
    p.circle_filled(bead, 6.0 * k, P.corona.lerp_to_gamma(P.iris, e.woke));
    p
}

/// The eye alone on the whole of `r`. Gives where it is and the line under it where the words begin.
pub fn stage(ui: &Ui, r: Rect, turn: f32, open: f32, woke: f32) -> (Rect, f32) {
    stage_at_work(ui, r, turn, open, woke, false)
}
/// The same while something is being done: it moves, so that a long step does not look like a program that stopped.
pub fn stage_at_work(ui: &Ui, r: Rect, turn: f32, open: f32, woke: f32, works: bool) -> (Rect, f32) {
    let alive = motion::on(ui.ctx(), egui::Id::unique("eclipse-alive"), works && motion::full(ui.ctx()), 0.9);
    if alive > 0.0 {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }
    let k = (r.height() / 780.0).clamp(0.6, 1.25);
    let (pupil, c) = (84.0 * k, pos2(r.center().x, r.top() + 226.0 * k));
    ui.painter().rect_filled(r, 0.0, P.bg);
    let far = 260.0 * k;
    // whole near the ring, gone before the end of the needles and before the words
    let light = |q: Pos2| {
        let away = 1.0 - ((q.distance(c) - pupil) / far).clamp(0.0, 1.0);
        away.powf(0.8) * ((q.y - r.top()) / (80.0 * k)).clamp(0.0, 1.0) * (1.0 - ((q.y - c.y - pupil) / (110.0 * k)).clamp(0.0, 1.0))
    };
    eye(ui, r, c, &Eye { pupil, turn, open, woke, alive }, light);
    (Rect::from_center_size(c, Vec2::splat(pupil * 2.0)), c.y + pupil + 62.0 * k)
}

/// A title and a line in the middle, from `y` down. Gives where they end.
pub fn words(ui: &Ui, r: Rect, y: f32, title: &str, line: &str) -> f32 {
    let wide = (r.width() - 80.0).min(720.0);
    let mut y = y;
    for (text, font, color, rows, gap) in [(title, crate::theme::display(34.0), P.strong, 1, 6.0), (line, egui::FontId::proportional(14.5), P.soft, 3, 0.0)] {
        for row in &centred(ui, text, font, color, wide, rows) {
            ui.painter().galley(pos2(r.center().x - row.size().x / 2.0, y), row.clone(), color);
            y += row.size().y;
        }
        y += gap;
    }
    y
}
/// Each line on its own, to be put in the middle.
fn centred(ui: &Ui, text: &str, font: egui::FontId, color: egui::Color32, wide: f32, rows: usize) -> Vec<std::sync::Arc<egui::Galley>> {
    let all = ui::text_in(ui, text, font.clone(), color, wide, rows);
    all.rows.iter().map(|row| ui::text_in(ui, row.text().trim_end(), font.clone(), color, f32::INFINITY, 1)).collect()
}

/// The bar at the top: the mark, the name and the version, and it moves the window. Its buttons, from the right: the icon, the
/// name, and what a click sends.
pub fn title_bar(ui: &mut Ui, version: &str, max: bool, buttons: &[(&'static str, &str, egui::ViewportCommand)]) {
    use egui::{Align, Layout, RichText, Sense, ViewportCommand};
    let bar = ui.max_rect();
    let r = ui.interact(bar, ui.scope_id().with("drag"), Sense::CLICK | Sense::DRAG); // not a stop of the Tab key, nor are its buttons: Alt+F4
    if r.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if r.double_clicked() && buttons.iter().any(|b| matches!(b.2, ViewportCommand::Maximized(_))) {
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
    }
    ui.horizontal_centered(|ui| {
        ui.add_space(16.0);
        ui::icon(ui, "DarkHubMark", 18.0, P.corona);
        ui.label(RichText::new("DarkHub").font(crate::theme::display(14.0)).color(P.strong));
        ui.label(RichText::new(version).font(crate::theme::mono(10.5)).color(P.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| window_buttons(ui, bar.height(), buttons));
    });
}
/// From the right.
pub fn window_buttons(ui: &mut Ui, tall: f32, buttons: &[(&'static str, &str, egui::ViewportCommand)]) {
    use egui::{Sense, ViewportCommand, WidgetInfo};
    ui.spacing_mut().item_spacing.x = 0.0;
    for (icon, name, cmd) in buttons {
        let (rect, r) = ui.allocate_exact_size(vec2(46.0, tall), Sense::CLICK);
        r.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, *name));
        let h = motion::on(ui.ctx(), r.id, r.hovered(), motion::FAST);
        ui.painter().rect_filled(rect, 0.0, (if *cmd == ViewportCommand::Close { egui::Color32::from_rgb(196, 43, 28) } else { P.raised }).gamma_multiply(h));
        ui::icon_at(ui, icon, rect.center(), if matches!(*icon, "Square" | "Restore") { 12.0 } else { 14.0 }, P.muted.lerp_to_gamma(P.strong, h));
        if r.clicked() {
            ui.ctx().send_viewport_cmd(cmd.clone());
        }
    }
}
/// A window without the system frame has no resize border of its own.
pub fn resize_border(ui: &Ui) {
    use egui::viewport::{ResizeDirection as D, ViewportCommand};
    use egui::CursorIcon;
    let ctx = ui.ctx();
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let r = ctx.content_rect();
    let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let e = 5.0;
    let (w, ea, n, s) = (p.x < r.left() + e, p.x > r.right() - e, p.y < r.top() + e, p.y > r.bottom() - e);
    let (dir, cur) = match (n, s, w, ea) {
        (true, _, true, _) => (D::NorthWest, CursorIcon::ResizeNwSe),
        (true, _, _, true) => (D::NorthEast, CursorIcon::ResizeNeSw),
        (_, true, true, _) => (D::SouthWest, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (D::SouthEast, CursorIcon::ResizeNwSe),
        (true, ..) => (D::North, CursorIcon::ResizeVertical),
        (_, true, ..) => (D::South, CursorIcon::ResizeVertical),
        (_, _, true, _) => (D::West, CursorIcon::ResizeHorizontal),
        (_, _, _, true) => (D::East, CursorIcon::ResizeHorizontal),
        _ => return,
    };
    ctx.set_cursor_icon(cur);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}
