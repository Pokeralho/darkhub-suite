//! The curve of a fan, drawn: temperature across, speed up, five points that go where they are dragged, and the PC of now
//! walking on the line. Used by the fans of the motherboard and by those of the graphics card.
use dh_core::i18n::I18n;
use dh_core::sensors::fans::Points;
use dh_core::theme::{self, P};
use eframe::egui::{self, Align2, Color32, CursorIcon, EventFilter, Id, Key, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2};

/// What the chart shows (°C). Before it everything is cold, after it everything burns.
const COLD: f32 = 20.0;
const END: f32 = 100.0;
const HOT: f32 = 90.0;

pub struct Chart<'a> {
    /// Of the fan, for screen readers.
    pub name: &'a str,
    pub tall: f32,
    /// The points also go to other temperatures, and not only up and down.
    pub free: bool,
    pub speeds: (u8, u8),
    /// The speed at each temperature, as whoever turns the fan counts it.
    pub at: &'a dyn Fn(&Points, f32) -> f32,
    pub now: Option<f32>,
}

/// A point went to another place. The others move only when they are in the way: a fan never slows down as the PC heats.
pub fn moved(mut p: Points, i: usize, (heat, speed): (f32, f32), free: bool, (least, most): (u8, u8)) -> Points {
    if free {
        let low = if i == 0 { 20 } else { p[i - 1].0 + 2 };
        let high = if i == 4 { 88 } else { p[i + 1].0 - 2 };
        p[i].0 = (heat.round().clamp(0.0, 100.0) as u8).clamp(low.min(high), high);
    }
    let s = (speed.round().clamp(0.0, 100.0) as u8).clamp(least, most);
    p[i].1 = s;
    p[..i].iter_mut().for_each(|x| x.1 = x.1.min(s));
    p[i + 1..].iter_mut().for_each(|x| x.1 = x.1.max(s));
    p
}

/// Blue while it is cool, amber, and red where it burns.
fn heat(h: f32) -> Color32 {
    let l = [(40.0, P.sky), (68.0, P.warn), (88.0, P.bad)];
    if h <= l[0].0 {
        return l[0].1;
    }
    l.windows(2).find(|w| h <= w[1].0).map_or(l[2].1, |w| w[0].1.lerp_to_gamma(w[1].1, (h - w[0].0) / (w[1].0 - w[0].0)))
}

/// True: the person changed it.
pub fn show(ui: &mut Ui, t: &I18n, c: &Chart, p: &mut Points) -> bool {
    let on = ui.is_enabled();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), c.tall), Sense::click_and_drag());
    let plot = Rect::from_min_max(r.min + vec2(36.0, 12.0), r.max - vec2(12.0, 22.0));
    let at = |h: f32, s: f32| pos2(egui::remap(h, COLD..=END, plot.x_range()), egui::remap(s, 0.0..=100.0, plot.bottom()..=plot.top()));
    let back = |q: Pos2| (egui::remap(q.x, plot.x_range(), COLD..=END), egui::remap(q.y, plot.bottom()..=plot.top(), 0.0..=100.0));
    let spot = |p: &Points, i: usize| at(f32::from(p[i].0), f32::from(p[i].1));
    let was = *p;

    // the nearest point comes along from wherever the drag begins: nobody has to hit a dot
    let nearest = |p: &Points, q: Pos2| (0..5).min_by(|a, b| spot(p, *a).distance_sq(q).total_cmp(&spot(p, *b).distance_sq(q))).unwrap_or(0);
    let held_id: Id = resp.id.with("held");
    let pressed = ui.input(|i| i.pointer.press_origin()).filter(|_| resp.is_pointer_button_down_on() && on);
    let held = match pressed {
        Some(q) => Some(ui.data_mut(|d| *d.get_temp_mut_or_insert_with(held_id, || nearest(p, q)))),
        None => {
            ui.data_mut(|d| d.remove::<usize>(held_id));
            None
        }
    };
    if let Some((i, q)) = held.zip(resp.interact_pointer_pos()).filter(|_| resp.dragged() || resp.clicked()) {
        *p = moved(*p, i, back(q), c.free, c.speeds);
    }
    let over = held.or_else(|| resp.hover_pos().filter(|_| on).map(|q| nearest(p, q)).filter(|i| resp.hover_pos().is_some_and(|q| spot(p, *i).distance(q) < 40.0)));
    if over.is_some() {
        ui.ctx().set_cursor_icon(if held.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab });
    }

    // the keyboard: each point is a stop of Tab, and the arrows carry it
    let mut focus = None;
    for i in 0..5 {
        let id = resp.id.with(("point", i));
        let k = ui.interact(Rect::from_center_size(spot(p, i), vec2(26.0, 26.0)), id, Sense::focusable_noninteractive());
        let say = t.tx("{f} a {n} °C", "{f} at {n} °C").replace("{f}", c.name).replace("{n}", &p[i].0.to_string());
        k.widget_info(|| WidgetInfo::slider(on, f64::from(p[i].1), &say));
        if !on || !k.has_focus() {
            continue;
        }
        focus = Some(i);
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
        let (dx, dy) = ui.input(|k| {
            let n = |a, b| k.num_presses(a) as f32 - k.num_presses(b) as f32;
            (n(Key::ArrowRight, Key::ArrowLeft), n(Key::ArrowUp, Key::ArrowDown))
        });
        if dx != 0.0 || dy != 0.0 {
            *p = moved(*p, i, (f32::from(p[i].0) + dx, f32::from(p[i].1) + dy), c.free, c.speeds);
        }
    }
    if !ui.is_rect_visible(r) {
        return *p != was;
    }

    let ink = ui.painter().clone();
    let dim = |x: Color32| if on { x } else { x.gamma_multiply(0.4) };
    let say = |q: Pos2, a: Align2, s: String, x: Color32| _ = ink.text(q, a, s, theme::mono(10.5), x);
    ink.rect_filled(Rect::from_min_max(at(HOT, 100.0), at(END, 0.0)), 0.0, P.bad.gamma_multiply(0.10));
    for s in [0.0, 25.0, 50.0, 75.0, 100.0] {
        let y = at(COLD, s).y;
        ink.hline(plot.x_range(), y, Stroke::new(1.0, P.line));
        say(pos2(plot.left() - 6.0, y), Align2::RIGHT_CENTER, format!("{s:.0}%"), P.muted);
    }
    for h in (2..=10).map(|h| h as f32 * 10.0) {
        let x = at(h, 0.0).x;
        ink.vline(x, plot.y_range(), Stroke::new(1.0, P.line.gamma_multiply(0.5)));
        say(pos2(x, plot.bottom() + 6.0), Align2::CENTER_TOP, format!("{h:.0}°"), P.muted);
    }
    // slower than this it does not go
    if c.speeds.0 > 0 {
        ink.extend(Shape::dashed_line(&[at(COLD, c.speeds.0.into()), at(END, c.speeds.0.into())], Stroke::new(1.0, P.muted.gamma_multiply(0.6)), 3.0, 4.0));
    }

    // every half degree, and each point itself, so that no corner is cut
    let mut hs: Vec<f32> = (0..=160).map(|i| COLD + i as f32 / 2.0).chain(p.iter().map(|x| x.0.into())).chain([HOT - 0.01]).collect();
    hs.sort_by(f32::total_cmp);
    let line: Vec<(Pos2, Color32)> = hs.iter().map(|h| (at(*h, (c.at)(p, *h)), dim(heat(*h)))).collect();
    let mut fill = Mesh::default();
    for (n, (q, x)) in line.iter().enumerate() {
        fill.colored_vertex(*q, x.gamma_multiply(0.34));
        fill.colored_vertex(pos2(q.x, plot.bottom()), x.gamma_multiply(0.03));
        if n > 0 {
            let k = n as u32 * 2;
            fill.add_triangle(k - 2, k - 1, k);
            fill.add_triangle(k - 1, k, k + 1);
        }
    }
    ink.add(fill);
    line.windows(2).for_each(|w| _ = ink.line_segment([w[0].0, w[1].0], Stroke::new(2.6, w[1].1)));

    // the PC of now, that walks and does not jump
    let live = c.now.filter(|_| on).map(|h| ui.ctx().animate_value_with_time(resp.id.with("now"), h.clamp(COLD, END), 0.6));
    if let Some(h) = live {
        let s = (c.at)(p, h);
        let (q, x) = (at(h, s), heat(h));
        ink.extend(Shape::dashed_line(&[pos2(q.x, plot.bottom()), q], Stroke::new(1.0, x), 4.0, 3.0));
        [(13.0, 0.10), (9.5, 0.22)].iter().for_each(|(d, a)| _ = ink.circle_filled(q, *d, x.gamma_multiply(*a)));
        ink.circle_filled(q, 5.5, x);
        ink.circle_filled(q, 2.5, P.strong);
    }
    for i in 0..5 {
        let (q, x) = (spot(p, i), dim(heat(p[i].0.into())));
        let big = ui.ctx().animate_bool(resp.id.with(("big", i)), over == Some(i) || focus == Some(i));
        ink.circle_filled(q, 9.0 + 5.0 * big, x.gamma_multiply(0.18 * big));
        ink.circle(q, 5.5 + 1.5 * big, P.card, Stroke::new(2.2, x));
    }
    // the numbers of the point in the hand, or else those of now
    let bubble = match over.or(focus) {
        Some(i) => Some((spot(p, i), format!("{} °C  {}%", p[i].0, p[i].1), P.strong)),
        None => live.map(|h| (at(h, (c.at)(p, h)), format!("{h:.0} °C  {:.0}%", (c.at)(p, h)), heat(h))),
    };
    if let Some((q, s, x)) = bubble {
        let g = ink.layout_no_wrap(s, theme::mono(11.5), x);
        let size = g.size() + vec2(14.0, 8.0);
        let y = if q.y - 18.0 - size.y < r.top() { q.y + 16.0 } else { q.y - 16.0 - size.y };
        let b = Rect::from_min_size(pos2((q.x - size.x / 2.0).clamp(plot.left(), plot.right() - size.x), y), size);
        ink.rect(b, 6.0, P.raised, Stroke::new(1.0, P.line_strong), egui::StrokeKind::Inside);
        ink.galley(b.min + vec2(7.0, 4.0), g, x);
    }
    *p != was
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    use egui_kittest::{Harness, kittest::Queryable};

    const F: Points = [(35, 30), (50, 40), (60, 55), (70, 75), (80, 100)];
    #[test]
    fn a_point_pushes_the_others_only_when_they_are_in_the_way() {
        let go = |i, to| moved(F, i, to, true, (20, 100));
        assert_eq!(go(2, (63.0, 60.0)), [(35, 30), (50, 40), (63, 60), (70, 75), (80, 100)]);
        assert_eq!(go(2, (90.0, 90.0)), [(35, 30), (50, 40), (68, 90), (70, 90), (80, 100)], "it stops beside the next one");
        assert_eq!(go(2, (0.0, 0.0)), [(35, 20), (50, 20), (52, 20), (70, 75), (80, 100)]);
        assert_eq!((go(0, (-9.0, 30.0))[0].0, go(4, (300.0, 100.0))[4].0), (20, 88));
        assert_eq!(moved(F, 1, (10.0, 45.0), false, (20, 100))[1], (50, 45), "only up and down");
    }
    #[test]
    fn the_mouse_and_the_keyboard_carry_a_point() {
        let mut h = Harness::builder().with_size([520.0, 260.0]).build_ui_state(|ui, p: &mut Points| {
            let at = |p: &Points, h: f32| dh_core::sensors::fans::height(*p, h);
            show(ui, &I18n::new(Lang::Pt), &Chart { name: "CPU", tall: 200.0, free: true, speeds: (20, 100), at: &at, now: Some(62.0) }, p);
        }, F);
        h.step();
        let from = h.get_by_label("CPU a 60 °C").rect().center();
        // a drag that begins beside the dot
        h.drag_at(from + vec2(6.0, 4.0));
        h.step();
        h.hover_at(from + vec2(6.0, -30.0));
        h.step();
        h.drop_at(from + vec2(6.0, -30.0));
        h.step();
        let p = *h.state();
        assert!(p[2].1 > 65 && (60..=62).contains(&p[2].0) && p[0] == F[0] && p[4] == F[4], "{p:?}");
        h.get_by_label("CPU a 35 °C").focus();
        h.step();
        h.key_press(Key::ArrowUp);
        h.step();
        h.key_press(Key::ArrowRight);
        h.step();
        assert_eq!(h.state()[0], (36, 31));
    }
}
