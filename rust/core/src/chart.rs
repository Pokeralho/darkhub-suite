//! One chart for the whole app. Its place comes from the clock and it is drawn a little late, so the next sample is already
//! there when the line reaches it: it glides instead of jumping once a second, and what was drawn never changes. Between two
//! readings the line is straight: any other curve would run faster in the middle than at the ends, and that is seen as a stutter.
use crate::Cx;
use crate::history::{Bucket, Metric};
use crate::i18n::I18n;
use crate::kit::text_in;
use crate::motion;
use crate::theme::{self, P};
use eframe::egui::{self, Color32, Id, Mesh, Pos2, Rect, Response, Shape, Stroke, StrokeKind, Ui, epaint::PathStroke, pos2, vec2};
use std::time::Duration;

/// How far behind the clock a gliding line is drawn, in seconds.
const LATE: f64 = 1.25;
/// Samples further apart than this do not belong to one line: the PC slept. On a PC at its limit they can be some seconds apart.
const GAP: f64 = 10.0;

pub struct Line {
    /// Time and value, oldest first. `None`: it could not be read, and the line has a gap there.
    pub samples: Vec<(f64, Option<f32>)>,
    pub tint: Color32,
}

pub struct Look<'a> {
    /// The present, on the clock of the samples.
    pub now: f64,
    /// How much of the past fits.
    pub seconds: f64,
    /// `None`: a percentage, always 0 to 100. Otherwise the top follows the values and is never under this.
    pub least: Option<f32>,
    /// A dashed line: the limit of the part.
    pub limit: Option<f32>,
    /// The ends of the time axis are written under the line.
    pub axis: bool,
    /// How a value is written.
    pub say: &'a dyn Fn(f32) -> String,
}

/// The smallest round number that is not under `v`.
fn nice(v: f32) -> f32 {
    if v <= 0.0 || !v.is_finite() {
        return 1.0;
    }
    let ten = 10f32.powf(v.log10().floor());
    [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0].into_iter().map(|n| n * ten).find(|n| *n >= v * 0.9999).unwrap_or(10.0 * ten)
}

/// The top of the scale. It goes up at once and comes down only when most of it is empty. Without a fixed one its number is
/// written there, when the chart is tall enough: a line says nothing without it.
fn top(ui: &Ui, r: Rect, id: Id, max: f32, look: &Look) -> f32 {
    let Some(least) = look.least else { return 100.0 };
    let need = if max * 1.02 <= least { least } else { nice(max * 1.1) };
    let held = ui.data_mut(|d| {
        let h = d.get_temp_mut_or(id, need);
        if need > *h || max < *h * 0.4 {
            *h = need;
        }
        *h
    });
    if r.height() >= 48.0 {
        let g = text_in(ui, &(look.say)(held), theme::mono(10.0), P.muted, 90.0, 1);
        ui.painter().hline(r.left() + g.size().x + 6.0..=r.right(), r.top(), Stroke::new(1.0, P.line));
        ui.painter().galley(pos2(r.left(), r.top() - g.size().y / 2.0), g, P.muted);
    }
    motion::to(ui.ctx(), id.with("to"), held, motion::SLOW)
}

/// The points of a line up to `edge`, one list for each stretch without gaps. The last one is on the way to the next reading.
fn runs(samples: &[(f64, Option<f32>)], edge: f64) -> Vec<Vec<(f64, f32)>> {
    let mut all: Vec<Vec<(f64, f32)>> = vec![vec![]];
    let mut last: Option<(f64, f32)> = None;
    for (at, v) in samples {
        let Some(v) = *v else {
            last = None;
            continue;
        };
        match last {
            Some((ta, a)) if at - ta <= GAP && ta < edge => {
                let cut = at.min(edge);
                let u = (cut - ta) / (at - ta).max(1e-6);
                all.last_mut().expect("starts with one").push((cut, a + (v - a) * u as f32));
            }
            _ if *at <= edge => all.push(vec![(*at, v)]),
            _ => {}
        }
        last = Some((*at, v));
    }
    all.retain(|r| !r.is_empty());
    all
}

/// Where the mouse is on some chart of the page, in seconds before the present: every other chart marks the same moment.
fn moment(ui: &Ui, r: Rect, over: &Response, span: f64) -> Option<(f64, bool)> {
    let (id, pass) = (Id::unique("dh-chart-moment"), ui.ctx().cumulative_pass_nr());
    if let Some(p) = over.hover_pos().filter(|p| r.expand2(vec2(0.0, 6.0)).contains(*p)) {
        let back = f64::from((r.right() - p.x) / r.width().max(1.0)) * span;
        ui.data_mut(|d| d.insert_temp(id, (pass, back)));
        return Some((back, true));
    }
    let (seen, back) = ui.data(|d| d.get_temp::<(u64, f64)>(id))?;
    (pass <= seen + 1 && back <= span).then_some((back, false))
}

fn ago(t: &I18n, back: f64) -> String {
    let s = back.round() as i64;
    match s {
        ..=0 => t.tx("agora", "now").into(),
        1..100 => t.tx("há {n} s", "{n} s ago").replace("{n}", &s.to_string()),
        100..3570 => t.tx("há {n} min", "{n} min ago").replace("{n}", &(s as f64 / 60.0).round().to_string()),
        _ => t.tx("há {n} h", "{n} h ago").replace("{n}", &(s as f64 / 3600.0).round().to_string()),
    }
}

/// Writes both ends of the time under the line; what it gives back is left for the line.
fn axis(ui: &Ui, r: Rect, t: &I18n, span: f64) -> Rect {
    let small = |x: f32, a: egui::Align2, s: &str| ui.painter().text(pos2(x, r.bottom()), a, s, theme::mono(10.0), P.muted);
    small(r.left(), egui::Align2::LEFT_BOTTOM, &ago(t, span));
    small(r.right(), egui::Align2::RIGHT_BOTTOM, t.tx("agora", "now"));
    r.with_max_y(r.bottom() - 16.0)
}

/// Values at the moment under the mouse, on a small card that stays inside the chart.
fn pill(ui: &Ui, r: Rect, x: f32, when: Option<&str>, values: &[(Color32, String)]) {
    let p = ui.painter();
    p.vline(x, r.y_range(), Stroke::new(1.0, P.line_strong));
    let mut parts: Vec<_> = values.iter().map(|(c, s)| (Some(*c), text_in(ui, s, theme::mono(11.0), P.strong, 160.0, 1))).collect();
    parts.extend(when.map(|s| (None, text_in(ui, s, theme::mono(11.0), P.muted, 160.0, 1))));
    let wide: f32 = parts.iter().map(|(c, g)| g.size().x + if c.is_some() { 19.0 } else { 8.0 }).sum::<f32>() + 8.0;
    let at = Rect::from_min_size(pos2((x - wide / 2.0).clamp(r.left(), (r.right() - wide).max(r.left())), r.top()), vec2(wide, 20.0));
    p.rect(at, 6.0, P.raised, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
    let mut x = at.left() + 8.0;
    for (c, g) in parts {
        if let Some(c) = c {
            p.circle_filled(pos2(x + 3.0, at.center().y), 3.0, c);
            x += 11.0;
        }
        let wide = g.size().x;
        p.galley(pos2(x, at.center().y - g.size().y / 2.0), g, P.strong);
        x += wide + 8.0;
    }
}

/// The value nearest to a moment.
fn nearest(samples: &[(f64, Option<f32>)], at: f64) -> Option<f32> {
    let n = samples.partition_point(|s| s.0 < at);
    let near = [n.checked_sub(1), Some(n)].into_iter().flatten().filter_map(|i| samples.get(i)).min_by(|a, b| (a.0 - at).abs().total_cmp(&(b.0 - at).abs()))?;
    near.1.filter(|_| (near.0 - at).abs() <= GAP)
}

/// Draws in `r`, inside a card that somebody else owns. `over` is what the mouse has to be on: the card, or the chart itself.
/// The first line is filled down to the base.
pub fn paint(ui: &Ui, r: Rect, over: &Response, t: &I18n, look: &Look, lines: &[Line]) {
    if !ui.is_rect_visible(r) || r.width() < 8.0 {
        return;
    }
    let ends = |f: fn(&Line) -> Option<&(f64, Option<f32>)>| lines.iter().filter_map(f).map(|s| s.0);
    let (Some(first), Some(last)) = (ends(|l| l.samples.first()).reduce(f64::min), ends(|l| l.samples.last()).reduce(f64::max)) else { return };
    // a short one is late even when it does not glide, so that nothing jumps when the window gets or loses the focus
    let short = look.seconds <= 120.0;
    let edge = if short { look.now - LATE } else { last };
    // it starts with a few seconds and widens with the history, so the line fills the card from the beginning
    let span = (edge - first).clamp(5.0, look.seconds);
    let r = if look.axis { axis(ui, r, t, span) } else { r };
    let max = lines.iter().flat_map(|l| &l.samples).filter(|s| s.0 >= edge - span).filter_map(|s| s.1).chain(look.limit).fold(0.0, f32::max);
    let top = top(ui, r, over.id.with("top"), max, look).max(0.001);
    let x = |at: f64| r.right() - ((edge - at) / span) as f32 * r.width();
    let y = |v: f32| r.bottom() - (v / top).clamp(0.0, 1.0) * r.height();
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r.expand(3.0)));
    if let Some(l) = look.limit {
        p.extend(Shape::dashed_line(&[pos2(r.left(), y(l)), pos2(r.right(), y(l))], Stroke::new(1.0, P.line_strong), 5.0, 4.0));
    }
    let left = r.left();
    let faded = move |c: Color32, x: f32| c.gamma_multiply(((x - left) / 28.0).clamp(0.0, 1.0));
    for (n, l) in lines.iter().enumerate() {
        let tint = l.tint;
        for run in runs(&l.samples, edge) {
            let pts: Vec<Pos2> = run.iter().map(|(at, v)| pos2(x(*at), y(*v))).collect();
            if n == 0 {
                p.add(Shape::mesh(under(&pts, r.bottom(), |x| faded(tint, x))));
            }
            let end = *pts.last().expect("not empty");
            if pts.len() > 1 {
                p.add(Shape::line(pts, PathStroke::new_uv(1.6, move |_, q| faded(tint, q.x))));
            }
            if run.last().is_some_and(|q| q.0 > edge - GAP) {
                p.circle_filled(end, 4.5, P.card);
                p.circle_filled(end, 3.0, tint);
            }
        }
    }
    if let Some((back, mine)) = moment(ui, r, over, span) {
        let at = edge - back;
        let values: Vec<_> = lines.iter().filter_map(|l| nearest(&l.samples, at).map(|v| (l.tint, (look.say)(v)))).collect();
        if !values.is_empty() {
            pill(ui, r, x(at), mine.then(|| ago(t, back)).as_deref(), &values);
        }
    }
    if short && motion::flows(ui.ctx()) {
        // a value that jumps takes the end of its line up or down much faster than the time takes it to the side
        let (up, bend) = lines.iter().filter_map(|l| way(&l.samples, edge)).fold((0.0, 1.0), |a, w| (w.0.max(a.0), w.1.min(a.1)));
        ui.ctx().request_repaint_after(pace((r.width() / span as f32).hypot(up * r.height() / top), bend));
    }
}

/// How fast the end of a line goes up or down, in values a second, and how many seconds until it takes another way.
fn way(samples: &[(f64, Option<f32>)], edge: f64) -> Option<(f32, f32)> {
    let n = samples.partition_point(|s| s.0 <= edge);
    let (a, b) = (samples.get(n.checked_sub(1)?)?, samples.get(n)?);
    Some((((b.1? - a.1?) / (b.0 - a.0) as f32).abs(), (b.0 - edge) as f32))
}

/// When to draw again a line whose end moves `speed` points a second: before it moved half a point, and where it bends. A small
/// chart with a calm value costs little.
fn pace(speed: f32, bend: f32) -> Duration {
    Duration::from_secs_f32((0.4 / speed.max(0.1)).min(bend).clamp(1.0 / 30.0, 0.25))
}

/// The fill between a line and the base.
fn under(pts: &[Pos2], base: f32, tint: impl Fn(f32) -> Color32) -> Mesh {
    let mut m = Mesh::default();
    for (i, q) in pts.iter().enumerate() {
        m.colored_vertex(*q, tint(q.x).gamma_multiply(0.22));
        m.colored_vertex(pos2(q.x, base), tint(q.x).gamma_multiply(0.015));
        if i > 0 {
            let v = (i * 2) as u32;
            m.add_triangle(v - 2, v - 1, v);
            m.add_triangle(v - 1, v, v + 1);
        }
    }
    m
}

/// What a sensor did lately, with the ends of its time under it.
pub fn live(ui: &Ui, r: Rect, over: &Response, cx: &Cx, lines: &[(Metric, Color32)], seconds: f64, least: Option<f32>, say: &dyn Fn(f32) -> String) {
    let now = cx.sensors.now();
    let lines: Vec<Line> = {
        let g = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner());
        lines.iter().map(|(m, tint)| Line { samples: g.1.window(*m, now - LATE - seconds), tint: *tint }).collect()
    };
    paint(ui, r, over, cx.t, &Look { now, seconds, least, limit: None, axis: true, say }, &lines);
}

/// Long ranges, from `History::series`: the average as a line and, behind it, how far the readings went.
pub fn band(ui: &Ui, r: Rect, over: &Response, t: &I18n, look: &Look, s: &[Option<Bucket>], tint: Color32) {
    if !ui.is_rect_visible(r) || s.is_empty() {
        return;
    }
    let r = if look.axis { axis(ui, r, t, look.seconds) } else { r };
    let max = s.iter().flatten().map(|b| b.max).chain(look.limit).fold(0.0, f32::max);
    let top = top(ui, r, over.id.with("top"), max, look).max(0.001);
    let y = |v: f32| r.bottom() - (v / top).clamp(0.0, 1.0) * r.height();
    let step = r.width() / s.len() as f32;
    let x = |i: usize| r.left() + step * (i as f32 + 0.5);
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r.expand(3.0)));
    for run in s.iter().enumerate().collect::<Vec<_>>().split(|b| b.1.is_none()) {
        let run: Vec<(f32, Bucket)> = run.iter().filter_map(|(i, b)| b.map(|b| (x(*i), b))).collect();
        let mut m = Mesh::default();
        for (i, (x, b)) in run.iter().enumerate() {
            m.colored_vertex(pos2(*x, y(b.max)), tint.gamma_multiply(0.2));
            m.colored_vertex(pos2(*x, y(b.min)), tint.gamma_multiply(0.2));
            if i > 0 {
                let v = (i * 2) as u32;
                m.add_triangle(v - 2, v - 1, v);
                m.add_triangle(v - 1, v, v + 1);
            }
        }
        p.add(Shape::mesh(m));
        match &run[..] {
            [] => {}
            [(x, b)] => { p.circle_filled(pos2(*x, y(b.avg)), 1.6, tint); }
            _ => {
                let pts: Vec<Pos2> = run.iter().map(|(x, b)| pos2(*x, y(b.avg))).collect();
                p.add(Shape::mesh(under(&pts, r.bottom(), |_| tint)));
                p.add(Shape::line(pts, Stroke::new(1.6, tint)));
            }
        }
    }
    if let Some((back, mine)) = moment(ui, r, over, look.seconds) {
        let at = r.right() - (back / look.seconds) as f32 * r.width();
        if let Some(b) = s.get(((at - r.left()) / step).max(0.0) as usize).copied().flatten() {
            let (v, least, most) = ((look.say)(b.avg), (look.say)(b.min), (look.say)(b.max));
            let v = if least == most { v } else { format!("{v}  ({least} - {most})") };
            pill(ui, r, at, mine.then(|| ago(t, back)).as_deref(), &[(tint, v)]);
        }
    }
}

/// A bare line for a card or a row, oldest first; `top` is the value at the upper edge.
pub fn spark(ui: &Ui, r: Rect, values: &[f32], top: f32, tint: Color32) {
    if values.len() < 2 || !ui.is_rect_visible(r) {
        return;
    }
    let step = r.width() / (values.len() - 1) as f32;
    let pts: Vec<Pos2> = values.iter().enumerate().map(|(i, v)| pos2(r.left() + step * i as f32, r.bottom() - (v / top.max(0.001)).clamp(0.0, 1.0) * r.height())).collect();
    ui.painter().add(Shape::mesh(under(&pts, r.bottom(), |_| tint)));
    ui.painter().add(Shape::line(pts, Stroke::new(1.4, tint)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_uses_round_numbers() {
        assert_eq!([0.27, 1.0, 1.1, 21.0, 130.0, 7e6].map(nice), [0.3, 1.0, 1.5, 25.0, 150.0, 8e6]);
        assert_eq!((nice(0.0), nice(f32::NAN)), (1.0, 1.0));
    }

    /// What was drawn stays: a later moment only adds points at the end.
    #[test]
    fn the_past_does_not_change() {
        let s: Vec<_> = (0..20).map(|i| (f64::from(i), Some((i * 7 % 11) as f32))).collect();
        let at = |edge| runs(&s, edge).concat();
        let (a, b) = (at(7.3), at(12.9));
        assert_eq!(a[..a.len() - 1], b[..a.len() - 1]);
        assert_eq!(a.last().unwrap().0, 7.3);
        assert!(b.iter().all(|(_, v)| (0.0..=10.0).contains(v)), "past a real reading");
    }

    /// From one frame to the next every point moves the same distance, also the end of the line on its way to the next reading.
    #[test]
    fn it_moves_the_same_distance_every_time() {
        let s = [(0.0, Some(0.0)), (1.0, Some(10.0)), (2.0, Some(10.0))];
        let ends: Vec<f32> = (1..10).map(|i| runs(&s, f64::from(i) / 10.0)[0].last().unwrap().1).collect();
        assert!(ends.windows(2).all(|w| (w[1] - w[0] - 1.0).abs() < 1e-3), "{ends:?}");
        assert_eq!([0.2, 3.7, 16.0, 100.0].map(|v| pace(v, 1.0).as_millis()), [250, 108, 33, 33]);
    }

    /// The end of a line that jumps is drawn as often as it needs, and exactly where it turns.
    #[test]
    fn a_jump_is_followed() {
        let s = [(0.0, Some(5.0)), (1.0, Some(5.0)), (2.0, Some(95.0)), (3.0, None)];
        assert_eq!((way(&s, 0.25), way(&s, 1.5), way(&s, 2.5), way(&s, 9.0), way(&s, -1.0)), (Some((0.0, 0.75)), Some((90.0, 0.5)), None, None, None));
        assert_eq!([pace(3.7, 0.05), pace(3.7, 0.001), pace(40.0, 0.9)].map(|d| d.as_millis()), [50, 33, 33]);
    }

    #[test]
    fn a_gap_is_not_a_line() {
        let s = [(0.0, Some(1.0)), (1.0, Some(2.0)), (2.0, None), (3.0, Some(3.0)), (4.0, Some(4.0)), (60.0, Some(5.0)), (61.0, Some(5.0))];
        assert_eq!(runs(&s, 100.0).iter().map(Vec::len).collect::<Vec<_>>(), [2, 2, 2]);
        assert_eq!((nearest(&s, 0.9), nearest(&s, 30.0), nearest(&s, 2.1)), (Some(2.0), None, None));
    }
}
