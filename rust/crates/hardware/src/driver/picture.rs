//! The graphics card, drawn: its fans are the eyes of the brand.
use dh_core::motion;
use dh_core::theme::P;
use dh_core::ui;
use eframe::egui::{Color32, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// `turning`: something is being done with its driver, and the light goes round the fans.
pub fn card(ui: &Ui, r: Rect, tint: Color32, turning: bool) {
    let p = ui.painter();
    let (dark, edge) = (P.bg.lerp_to_gamma(tint, 0.05), P.line_strong.lerp_to_gamma(tint, 0.30));
    let body = Rect::from_min_max(r.min + vec2(11.0, 6.0), r.max - vec2(0.0, 16.0));
    // where the cables of the screens go in
    let plate = Rect::from_min_max(r.min, pos2(r.left() + 7.0, r.bottom() - 4.0));
    p.rect(plate, 2.0, P.raised, Stroke::new(1.0, edge), StrokeKind::Inside);
    for n in 0..3 {
        p.rect_filled(Rect::from_min_size(pos2(plate.left() + 2.0, body.top() + 12.0 + 20.0 * n as f32), vec2(3.0, 12.0)), 1.0, P.bg);
    }
    // the teeth that go into the board
    for n in 0..17 {
        let x = body.left() + 34.0 + 6.0 * n as f32 + if n > 4 { 5.0 } else { 0.0 };
        p.rect_filled(Rect::from_min_size(pos2(x, body.bottom() - 1.0), vec2(4.0, 9.0)), 1.0, P.corona.gamma_multiply(0.42));
    }
    p.add(ui::plate(body, P.card.lerp_to_gamma(tint, 0.07), edge));
    ui::glow(ui, body.shrink(1.0), body.right_top(), body.width() * 0.8, tint, 0.10);

    let fan = (body.height() * 0.415).min(body.width() * 0.22);
    let at = [0.265, 0.735].map(|x| pos2(body.left() + body.width() * x, body.center().y));
    // the cut between the two halves of the cooler
    let (c, h) = (body.center(), body.height() / 2.0);
    for x in [-3.0, 3.0] {
        p.line_segment([c + vec2(x + 5.0, -h + 9.0), c + vec2(x - 5.0, h - 9.0)], Stroke::new(1.0, edge.gamma_multiply(0.7)));
    }
    let turn = if turning && motion::flows(ui.ctx()) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        ui.input(|i| i.time * 0.6 % 1.0) as f32 * std::f32::consts::TAU
    } else {
        0.0
    };
    for (n, c) in at.into_iter().enumerate() {
        eye(ui, c, fan, tint, dark, edge, (-52.0f32).to_radians() + turn * if n == 0 { 1.0 } else { -1.0 });
    }
}

fn eye(ui: &Ui, c: Pos2, r: f32, tint: Color32, dark: Color32, edge: Color32, light: f32) {
    let p = ui.painter();
    p.circle(c, r + 2.5, P.bg.gamma_multiply(0.6), Stroke::new(1.0, edge.gamma_multiply(0.8)));
    p.circle_filled(c, r, dark);
    // the blades: strong where the light falls
    let to = Vec2::angled(light);
    ui::engraving(p, c, r * 0.36, r * 0.95, 54, tint.lerp_to_gamma(P.strong, 0.12), |q| 0.16 + 0.74 * (0.5 + 0.5 * (q - c).normalized().dot(to)).powi(2));
    ui::crescent(p, c, r, r * 0.13, light, tint);
    p.circle_filled(c, r * 0.30, P.bg);
    ui::crescent(p, c, r * 0.30, r * 0.07, light, tint);
    p.add(Shape::circle_filled(c - (r * 0.93) * to, (r * 0.07).max(1.6), tint));
}
