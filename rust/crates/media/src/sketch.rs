//! Small drawings that show what a page does before anybody reads a word of it. Under the mouse they move: `go`, 0..1.
use dh_core::theme::{self, P};
use dh_core::ui;
use eframe::egui::{self, Align2, Color32, Mesh, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

/// A sheet of a fixed size, drawn as large as it fits.
struct Sheet {
    at: Pos2,
    k: f32,
}
impl Sheet {
    fn new(r: Rect, size: Vec2, most: f32) -> Self {
        let k = (r.width() / size.x).min(r.height() / size.y).clamp(0.2, most);
        Self { at: r.center() - size * k / 2.0, k }
    }
    fn p(&self, x: f32, y: f32) -> Pos2 {
        self.at + self.k * vec2(x, y)
    }
    fn r(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.p(x, y), self.k * vec2(w, h))
    }
}

/// The lines of a text, by how wide its words are.
const TEXT: [&[f32]; 4] = [&[46.0, 30.0, 48.0], &[28.0, 60.0, 34.0], &[54.0, 40.0], &[34.0, 46.0, 26.0]];

/// Light that goes down a picture: it ends in a line at `y` and fades upwards.
pub fn beam(ui: &Ui, r: Rect, y: f32, tall: f32, tint: Color32) {
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    let mut m = Mesh::default();
    for (y, c) in [(y - tall, Color32::TRANSPARENT), (y, tint.gamma_multiply(0.30))] {
        m.colored_vertex(pos2(r.left(), y), c);
        m.colored_vertex(pos2(r.right(), y), c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 2, 3);
    p.add(Shape::mesh(m));
    p.hline(r.x_range(), y, Stroke::new(1.5, P.corona));
}

/// A picture, the eye that reads it, and its words coming out as a text.
pub fn read(ui: &Ui, r: Rect, tint: Color32, go: f32) {
    let s = Sheet::new(r, vec2(430.0, 206.0), 1.6);
    let (p, k) = (ui.painter(), s.k);
    let shot = s.r(0.0, 0.0, 170.0, 206.0);
    p.add(ui::plate(shot, P.raised, P.line_strong));
    // an eclipse over hills
    let sky = s.r(12.0, 12.0, 146.0, 84.0);
    p.rect_filled(sky, 5.0 * k, P.bg);
    let inside = p.with_clip_rect(ui.clip_rect().intersect(sky));
    ui::glow(ui, sky, s.p(102.0, 44.0), 90.0 * k, tint, 0.34);
    inside.circle_filled(s.p(102.0, 44.0), 21.0 * k, P.bg);
    ui::crescent(&inside, s.p(102.0, 44.0), 22.0 * k, 4.0 * k, -0.9, tint);
    for (a, b, c, tone) in [(66.0, 118.0, 176.0, 0.35), (4.0, 48.0, 96.0, 0.75)] {
        inside.add(Shape::convex_polygon(vec![s.p(a, 97.0), s.p(b, 97.0 - (c - a) * 0.36), s.p(c, 97.0)], P.card.lerp_to_gamma(P.line_strong, tone), Stroke::NONE));
    }
    let paper = s.r(260.0, 0.0, 170.0, 206.0);
    p.add(ui::plate(paper, P.card, P.line_strong));
    let scan = 104.0 + 92.0 * (0.5 + 0.5 * go);
    let mut caret = s.p(276.0, 30.0);
    for (n, line) in TEXT.iter().enumerate() {
        let (y, to) = (112.0 + 22.0 * n as f32, 34.0 + 38.0 * n as f32);
        let seen = ((scan - y) / 12.0).clamp(0.0, 1.0);
        let (mut x, mut out) = (14.0, 276.0);
        for w in *line {
            let b = s.r(x, y, *w, 9.0);
            p.rect_filled(b, 2.0 * k, P.faint.lerp_to_gamma(P.strong, 0.75 * seen));
            p.rect(b.expand(3.0 * k), 3.0 * k, tint.gamma_multiply(0.14 * seen), Stroke::new(1.0, tint.gamma_multiply(0.8 * seen)), StrokeKind::Inside);
            p.rect_filled(s.r(out, to, *w, 10.0), 2.0 * k, if n == 0 { tint } else { P.text }.gamma_multiply(seen));
            (x, out) = (x + w + 9.0, out + w + 8.0);
        }
        if seen > 0.5 {
            caret = s.p(out - 2.0, to - 4.0);
        }
    }
    p.rect_filled(Rect::from_min_size(caret, k * vec2(2.0, 18.0)), 0.0, P.corona);
    beam(ui, shot.shrink(1.0), s.p(0.0, scan).y, 44.0 * k, tint);
    for x in [179.0, 187.0, 243.0, 251.0] {
        p.circle_filled(s.p(x, 103.0), 1.8 * k, tint.gamma_multiply(0.45 + 0.55 * go));
    }
    ui::glyph_at(ui, "ScanText", tint, Rect::from_center_size(s.p(215.0, 103.0), Vec2::splat(42.0 * k)), go);
}

/// A long page, the lines of it that matter, and the short page they make.
pub fn gist(ui: &Ui, r: Rect, tint: Color32, go: f32) {
    let s = Sheet::new(r, vec2(360.0, 176.0), 1.5);
    let (p, k) = (ui.painter(), s.k);
    p.add(ui::plate(s.r(0.0, 0.0, 142.0, 176.0), P.raised, P.line_strong));
    p.add(ui::plate(s.r(218.0, 40.0, 142.0, 96.0), P.card, P.line_strong));
    let mut taken = 0;
    for n in 0..11 {
        let (y, wide) = (18.0 + 13.0 * n as f32, [112.0, 96.0, 108.0, 74.0][n % 4]);
        let bar = s.r(14.0, y, wide, 6.0);
        if ![2, 5, 9].contains(&n) {
            p.rect_filled(bar, 2.0 * k, P.faint);
            continue;
        }
        let to = s.r(232.0, 62.0 + 22.0 * taken as f32, wide, 8.0);
        p.rect_filled(bar.expand2(k * vec2(4.0, 3.0)), 3.0 * k, tint.gamma_multiply(0.22));
        p.rect_filled(bar, 2.0 * k, tint);
        p.rect_filled(to, 2.0 * k, P.text);
        // from its place to the other page
        let (a, b) = (bar.right_center() + vec2(8.0 * k, 0.0), to.left_center() - vec2(26.0 * k, 0.0));
        let line = egui::epaint::CubicBezierShape::from_points_stroke([a, a + vec2(44.0 * k, 0.0), b - vec2(44.0 * k, 0.0), b], false, Color32::TRANSPARENT, Stroke::new(1.2, tint.gamma_multiply(0.3 + 0.5 * go)));
        p.circle_filled(line.sample(0.15 + 0.7 * go), 2.4 * k, tint);
        p.add(line);
        taken += 1;
    }
}

/// The two keys that paste, going down one after the other.
pub fn keys(ui: &Ui, r: Rect, tint: Color32, go: f32) {
    let s = Sheet::new(r, vec2(172.0, 66.0), 1.4);
    let (p, k) = (ui.painter(), s.k);
    for (x, w, word, late) in [(0.0, 88.0, "Ctrl", 0.0), (110.0, 62.0, "V", 0.4)] {
        let down = ((go - late) / (1.0 - late)).clamp(0.0, 1.0);
        p.rect_filled(s.r(x, 6.0, w, 60.0), 13.0 * k, P.line_strong.lerp_to_gamma(tint, 0.35 * down));
        let cap = s.r(x, 5.0 * down, w, 58.0);
        p.rect(cap, 13.0 * k, P.raised.lerp_to_gamma(tint, 0.05 + 0.08 * down), Stroke::new(1.0, P.line_strong.lerp_to_gamma(tint, 0.3 + 0.7 * down)), StrokeKind::Inside);
        p.text(cap.center(), Align2::CENTER_CENTER, word, theme::medium(17.0 * k), P.strong);
    }
    let (c, l) = (s.p(99.0, 32.0), 4.0 * k);
    p.hline(c.x - l..=c.x + l, c.y, Stroke::new(1.5, P.muted));
    p.vline(c.x, c.y - l..=c.y + l, Stroke::new(1.5, P.muted));
}

/// A screen, and the piece of it that is being marked.
pub fn screen(ui: &Ui, r: Rect, tint: Color32, go: f32) {
    let s = Sheet::new(r, vec2(196.0, 108.0), 1.5);
    let (p, k) = (ui.painter(), s.k);
    p.add(ui::plate(s.r(0.0, 0.0, 196.0, 108.0), P.bg, P.line_strong));
    let marked = s.r(58.0, 32.0, 74.0, 32.0).lerp_towards(&s.r(24.0, 18.0, 146.0, 72.0), go);
    p.rect_filled(marked, 0.0, tint.gamma_multiply(0.12));
    let lit = p.with_clip_rect(ui.clip_rect().intersect(marked));
    for (n, line) in TEXT.iter().enumerate() {
        let (y, mut x) = (22.0 + 19.0 * n as f32, 32.0);
        for w in *line {
            let bar = s.r(x, y, *w, 7.0);
            p.rect_filled(bar, 2.0 * k, P.line_strong);
            lit.rect_filled(bar, 2.0 * k, P.text);
            x += w + 8.0;
        }
    }
    let (l, line) = (11.0 * k, Stroke::new(2.0, P.corona));
    for (c, x, y) in [(marked.left_top(), 1.0, 1.0), (marked.right_top(), -1.0, 1.0), (marked.left_bottom(), 1.0, -1.0), (marked.right_bottom(), -1.0, -1.0)] {
        p.add(Shape::line(vec![c + vec2(l * x, 0.0), c, c + vec2(0.0, l * y)], line));
    }
    p.circle_filled(marked.right_bottom(), 4.0 * k, P.bg);
    p.circle_filled(marked.right_bottom(), 2.8 * k, tint.lerp_to_gamma(P.iris, go));
}
