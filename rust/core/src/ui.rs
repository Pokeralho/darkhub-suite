//! Building blocks shared by every page.
use crate::motion;
use crate::theme::{self, P};
use eframe::egui::{self, Color32, CornerRadius, Margin, Response, RichText, Sense, Stroke, Ui, Vec2, vec2};
use std::collections::HashMap;
use std::sync::{LazyLock, mpsc};

pub use crate::kit::*;

/// The icons of the house, written by `core/assets/icons.py`. `Name*` is only the iris of `Name`.
static ICONS: LazyLock<HashMap<String, String>> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/icons.json")).expect("bundled icons are valid JSON"));

pub fn has_icon(name: &str) -> bool {
    ICONS.contains_key(name)
}

pub fn icon_image(name: &'static str, size: f32, color: Color32) -> egui::Image<'static> {
    let svg = ICONS.get(name).map_or(&[][..], |s| s.as_bytes());
    egui::Image::from_bytes(format!("bytes://dh-{name}.svg"), svg).fit_to_exact_size(Vec2::splat(size)).tint(color)
}

pub fn icon(ui: &mut Ui, name: &'static str, size: f32, color: Color32) -> Response {
    ui.add(icon_image(name, size, color))
}

/// Paints an icon at a place already allocated.
pub fn icon_at(ui: &Ui, name: &'static str, center: egui::Pos2, size: f32, color: Color32) {
    icon_image(name, size, color).paint_at(ui, egui::Rect::from_center_size(center, Vec2::splat(size)));
}

/// The same, and its iris wakes up: `lit` 0..1. True when this icon has one.
pub fn icon_lit(ui: &Ui, name: &'static str, center: egui::Pos2, size: f32, color: Color32, lit: f32) -> bool {
    icon_at(ui, name, center, size, color);
    let Some((key, svg)) = ICONS.get_key_value(&format!("{name}*")) else { return false };
    if lit > 0.0 {
        let r = egui::Rect::from_center_size(center, Vec2::splat(size));
        egui::Image::from_bytes(format!("bytes://dh-{key}.svg"), svg.as_bytes()).fit_to_exact_size(r.size()).tint(P.iris.gamma_multiply(lit)).paint_at(ui, r);
    }
    true
}

/// Header of a page without actions.
pub fn title(ui: &mut Ui, title: &str, sub: &str) {
    page(ui, title, sub, |_| {});
}

pub fn section(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::semibold(14.5)).color(P.strong));
}

pub fn help(ui: &mut Ui, text: &str) -> Response {
    ui.label(RichText::new(text).size(12.0).color(P.muted))
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    motion::staged(ui, |ui| {
        let back = ui.painter().add(egui::Shape::Noop);
        let r = egui::Frame::new().inner_margin(Margin::same(17)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
        ui.painter().set(back, plate(r.response.rect, P.card, P.line));
        ui.data_mut(|d| d.insert_temp(egui::Id::unique("dh-last-card"), Some((back, r.response.rect))));
        r.inner
    })
}

/// Fill, border and text of a button.
type Look = (Color32, Color32, Color32);

/// Light follows the pointer and the button gives in while held.
fn soft_button(ui: &mut Ui, enabled: bool, b: egui::Button, rest: Look, hot: Look) -> Response {
    let ctx = ui.ctx().clone();
    let id = ui.next_auto_id();
    let last = ctx.read_response(id).filter(|_| enabled && ui.is_enabled());
    let down = motion::on(&ctx, id.with("down"), last.as_ref().is_some_and(Response::is_pointer_button_down_on), motion::FAST);
    let h = motion::on(&ctx, id.with("hot"), last.is_some_and(|r| r.hovered()), motion::FAST);
    let mix = |a: Color32, b: Color32| a.lerp_to_gamma(b, h);
    let old = ui.style().clone();
    let w = &mut ui.visuals_mut().widgets;
    for s in [&mut w.inactive, &mut w.hovered, &mut w.active] {
        s.weak_bg_fill = mix(rest.0, hot.0);
        s.bg_stroke = Stroke::new(1.0, mix(rest.1, hot.1));
        s.fg_stroke.color = mix(rest.2, hot.2);
    }
    let r = motion::pressed(ui, down, |ui| ui.add_enabled(enabled, b));
    ui.set_style(old);
    if r.has_focus() {
        ui.painter().rect_stroke(r.rect.expand(2.0), 10, Stroke::new(1.5, P.corona), egui::StrokeKind::Outside);
    }
    r
}

/// A button with its icon at the left; without text only the icon.
fn with_icon<'a>(icon: Option<&'static str>, text: impl Into<egui::WidgetText>) -> egui::Button<'a> {
    let b = match icon {
        Some(i) => egui::Button::image_and_text(icon_image(i, 14.0, Color32::WHITE), text).image_tint_follows_text_color(true).gap(7.0),
        None => egui::Button::new(text.into()),
    };
    b.min_size(vec2(0.0, 32.0))
}
fn main_button(ui: &mut Ui, icon: Option<&'static str>, text: &str, enabled: bool) -> Response {
    let b = with_icon(icon, RichText::new(text).font(theme::semibold(12.5)));
    // while it waits for something it does not call for the eye
    let off = (P.card, P.line_strong, P.soft);
    let (rest, hot) = if enabled && ui.is_enabled() { ((P.corona, P.corona, P.ink), (P.corona_hover, P.corona_hover, P.ink)) } else { (off, off) };
    soft_button(ui, enabled, b, rest, hot)
}
/// A body of its own, also at rest: what can be pressed looks like it.
fn plain() -> (Look, Look) {
    ((P.raised, P.line_strong, P.text), (P.raised.lerp_to_gamma(P.line_strong, 0.5), P.faint, P.strong))
}
/// It cannot be pressed now: no body, so that it is not taken for one that can.
fn off() -> (Look, Look) {
    let l = (P.card.gamma_multiply(0.5), P.line, P.muted);
    (l, l)
}
fn plain_button(ui: &mut Ui, icon: Option<&'static str>, text: &str, enabled: bool) -> Response {
    let (rest, hot) = if enabled && ui.is_enabled() { plain() } else { off() };
    soft_button(ui, enabled, with_icon(icon, text), rest, hot)
}
fn risky_button(ui: &mut Ui, icon: Option<&'static str>, text: &str, enabled: bool) -> Response {
    let (rest, hot) = if enabled && ui.is_enabled() { ((P.card, P.bad.gamma_multiply(0.5), P.bad), (P.bad.gamma_multiply(0.14), P.bad, P.bad)) } else { off() };
    soft_button(ui, enabled, with_icon(icon, text), rest, hot)
}

/// The one main action of a view.
pub fn primary(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    main_button(ui, None, text, enabled)
}
/// The one main action of a view, with an icon.
pub fn go(ui: &mut Ui, icon: &'static str, text: &str, enabled: bool) -> Response {
    main_button(ui, Some(icon), text, enabled)
}

pub fn button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    plain_button(ui, None, text, enabled)
}
/// Any other action, with an icon.
pub fn act(ui: &mut Ui, icon: &'static str, text: &str, enabled: bool) -> Response {
    plain_button(ui, Some(icon), text, enabled)
}

pub fn danger(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    risky_button(ui, None, text, enabled)
}
/// Deletes or cannot be undone, with an icon.
pub fn risk(ui: &mut Ui, icon: &'static str, text: &str, enabled: bool) -> Response {
    risky_button(ui, Some(icon), text, enabled)
}

/// For rows and lists, where a full button would be too much.
pub fn small<'a>(ui: &mut Ui, text: impl egui::IntoAtoms<'a>) -> Response {
    let (rest, hot) = plain();
    soft_button(ui, true, egui::Button::new(text).small().min_size(vec2(0.0, 26.0)), rest, hot)
}

/// Small button with only an icon; `name` is what it says to the mouse and to the screen reader.
pub fn icon_button(ui: &mut Ui, icon: &'static str, name: &str) -> Response {
    // in a list there is one on every line: they show their body under the mouse
    let none = Color32::TRANSPARENT;
    let r = soft_button(ui, true, egui::Button::new("").min_size(vec2(30.0, 28.0)), (none, none, P.text), plain().1);
    icon_at(ui, icon, r.rect.center(), 15.0, if r.hovered() { P.strong } else { P.soft });
    let enabled = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    r.on_hover_text(name)
}

/// One option of a few; the chosen one is lit.
pub fn pick<'a>(ui: &mut Ui, on: bool, text: impl egui::IntoAtoms<'a>) -> Response {
    let v = motion::to(ui.ctx(), ui.next_auto_id().with("on"), f32::from(u8::from(on)), motion::BASE);
    let lit = |rest: Color32, to: Color32| rest.lerp_to_gamma(to, v);
    let edge = P.corona.gamma_multiply(0.65);
    let chosen = |power: f32| P.raised.lerp_to_gamma(P.corona, power);
    let r = soft_button(ui, true, egui::Button::new(text), (lit(P.raised.gamma_multiply(0.6), chosen(0.13)), lit(P.line, edge), lit(P.soft, P.strong)), (lit(P.raised, chosen(0.18)), lit(P.line_strong, edge), P.strong));
    r.ctx.accesskit_node_builder(r.id, |n| n.set_selected(on));
    r
}

pub fn choice<'a, T: PartialEq>(ui: &mut Ui, now: &mut T, value: T, text: impl egui::IntoAtoms<'a>) -> Response {
    let mut r = pick(ui, *now == value, text);
    if r.clicked() && *now != value {
        *now = value;
        r.mark_changed();
    }
    r
}

/// Row of tabs that wraps, so none is ever hidden. What comes after them in the same column fades in when the tab changes.
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, items: &[(T, &str)]) {
    tab_row(ui, current, &items.iter().map(|(t, s)| (*t, None, *s)).collect::<Vec<_>>());
}
/// The same with an icon in each one.
pub fn tabs_with<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, items: &[(T, &'static str, &str)]) {
    tab_row(ui, current, &items.iter().map(|(t, i, s)| (*t, Some(*i), *s)).collect::<Vec<_>>());
}
fn tab_row<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, items: &[(T, Option<&'static str>, &str)]) {
    let ctx = ui.ctx().clone();
    let id = ui.next_auto_id().with("tabs");
    let old = *current;
    ui.add_space(3.0);
    // the track goes 3 points past them, and so starts where the rest of the page does
    egui::Frame::new().inner_margin(Margin::symmetric(3, 0)).show(ui, |ui| ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
        // they sit on a track, so that a word alone also looks like something to choose
        let track = ui.painter().add(egui::Shape::Noop);
        let back = ui.painter().add(egui::Shape::Noop);
        let origin = ui.min_rect().min;
        let (mut here, mut all) = (None, egui::Rect::NOTHING);
        for (tab, icon, label) in items {
            let c = if old == *tab { P.strong } else { P.soft };
            let none = Color32::TRANSPARENT;
            let r = soft_button(ui, true, with_icon(*icon, *label), (none, none, c), (if old == *tab { none } else { P.raised.gamma_multiply(0.8) }, none, P.strong));
            all |= r.rect;
            if old == *tab {
                here = Some(r.rect);
                ctx.accesskit_node_builder(r.id, |n| n.set_selected(true));
            }
            if r.clicked() {
                *current = *tab;
            }
        }
        if let Some(r) = here {
            // the light slides to the chosen tab
            let go = |k: &str, v: f32| motion::to(&ctx, id.with(k), v, motion::BASE);
            let r = egui::Rect::from_min_size(origin + vec2(go("x", r.left() - origin.x), go("y", r.top() - origin.y)), vec2(go("w", r.width()), r.height()));
            ui.painter().set(back, egui::epaint::RectShape::new(r, 8, P.raised, Stroke::new(1.0, P.line_strong), egui::StrokeKind::Inside));
        }
        ui.painter().set(track, egui::epaint::RectShape::new(all.expand(3.0), 11, P.bg.gamma_multiply(0.7), Stroke::new(1.0, P.line), egui::StrokeKind::Inside));
    }));
    ui.add_space(7.0);
    let n = items.iter().position(|i| i.0 == old).unwrap_or(0);
    ui.multiply_opacity(motion::changed(&ctx, id, n));
}

/// Check box or radio button. The mark is drawn like a pen stroke when it is turned on; the bead of a radio grows.
pub struct Check<'a> {
    on: &'a mut bool,
    text: egui::WidgetText,
    round: bool,
}

impl<'a> Check<'a> {
    pub fn new(on: &'a mut bool, text: impl Into<egui::WidgetText>) -> Self {
        Self { on, text: text.into(), round: false }
    }
}

pub fn check(ui: &mut Ui, on: &mut bool, text: impl Into<egui::WidgetText>) -> Response {
    ui.add(Check::new(on, text))
}

pub fn radio<T: PartialEq>(ui: &mut Ui, now: &mut T, value: T, text: impl Into<egui::WidgetText>) -> Response {
    let mut on = *now == value;
    let r = ui.add(Check { on: &mut on, text: text.into(), round: true });
    if r.changed() {
        *now = value;
    }
    r
}

impl egui::Widget for Check<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        const BOX: f32 = 16.0;
        let lead = if self.text.is_empty() { BOX } else { BOX + 8.0 };
        let g = self.text.into_galley(ui, None, ui.available_width() - lead, egui::TextStyle::Button);
        let size = vec2(lead + g.size().x, g.size().y.max(ui.spacing().interact_size.y));
        let (rect, mut r) = ui.allocate_exact_size(size, Sense::click());
        if r.clicked() && !(self.round && *self.on) {
            *self.on = !*self.on;
            r.mark_changed();
        }
        let (on, enabled, role) = (*self.on, ui.is_enabled(), if self.round { egui::Role::RadioButton } else { egui::Role::CheckBox });
        r.widget_info(|| egui::WidgetInfo::selected(role, enabled, on, g.text()));
        if !ui.is_rect_visible(rect) {
            return r;
        }
        let ctx = ui.ctx();
        // the text is part of the name: a list that is filtered must not lend one row's movement to another
        let id = r.id.with(g.text());
        let v = motion::to(ctx, id, f32::from(u8::from(on)), motion::BASE);
        let hot = motion::on(ctx, id.with("hot"), r.hovered(), motion::FAST);
        let down = motion::on(ctx, id.with("down"), r.is_pointer_button_down_on(), motion::FAST);
        let c = egui::pos2(rect.left() + BOX / 2.0, rect.center().y);
        let b = egui::Rect::from_center_size(c, Vec2::splat(BOX * (1.0 - 0.08 * down)));
        let p = ui.painter();
        let radius = if self.round { 8 } else { 5 };
        let line = P.line_strong.lerp_to_gamma(P.soft, hot).lerp_to_gamma(P.corona, v);
        p.rect(b, radius, if self.round { P.bg } else { P.bg.lerp_to_gamma(P.corona, v) }, Stroke::new(1.0, line), egui::StrokeKind::Inside);
        if self.round {
            p.circle_filled(c, 4.0 * v, P.corona);
        } else if v > 0.0 {
            let (a, m, z) = (c + vec2(-3.7, 0.2), c + vec2(-1.2, 2.7), c + vec2(3.8, -2.7));
            let first = 0.35; // share of the stroke before the corner
            let mut pts = vec![a, a + (m - a) * (v / first).min(1.0)];
            if v > first {
                pts.push(m + (z - m) * ((v - first) / (1.0 - first)));
            }
            p.add(egui::Shape::line(pts, Stroke::new(1.8, P.ink)));
        }
        if r.has_focus() {
            p.rect_stroke(b.expand(2.0), radius + 2, Stroke::new(1.5, P.corona), egui::StrokeKind::Outside);
        }
        let at = egui::pos2(rect.left() + lead, rect.center().y - g.size().y / 2.0);
        p.galley(at, g, P.text.lerp_to_gamma(P.strong, hot));
        r
    }
}

/// Something is going on: the bead of the brand goes round its orbit.
pub fn spinner(ui: &mut Ui) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::new(egui::Role::ProgressIndicator));
    if ui.is_rect_visible(rect) {
        // thirty times a second is enough for a bead; a 240 Hz screen would draw the whole window for it
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(if motion::full(ui.ctx()) { 33 } else { 120 }));
        let a = ui.input(|i| i.time * 1.25 % 1.0) as f32 * std::f32::consts::TAU;
        let c = rect.center();
        ui.painter().circle_stroke(c, 6.0, Stroke::new(1.5, P.line_strong));
        // a tail that fades behind the bead
        for n in 1..=9 {
            ui.painter().circle_filled(c + 6.0 * Vec2::angled(a - n as f32 * 0.16), 1.0, P.corona.gamma_multiply(0.7 - n as f32 * 0.07));
        }
        ui.painter().circle_filled(c + 6.0 * Vec2::angled(a), 2.3, P.corona);
    }
    r
}

/// Arrow of what opens. `turn` in quarter turns clockwise from pointing right.
pub fn chevron(ui: &Ui, c: egui::Pos2, turn: f32, color: Color32) {
    let rot = egui::emath::Rot2::from_angle(turn * std::f32::consts::FRAC_PI_2);
    let pts = [vec2(-1.6, -3.4), vec2(1.8, 0.0), vec2(-1.6, 3.4)].map(|v| c + rot * v);
    ui.painter().add(egui::Shape::line(pts.to_vec(), Stroke::new(1.4, color)));
}

/// Section that folds, with the icon of the app.
pub fn fold(text: impl Into<egui::WidgetText>) -> egui::CollapsingHeader<'static> {
    egui::CollapsingHeader::new(text).icon(|ui, open, r| {
        let c = if r.hovered() { P.strong } else { P.muted };
        chevron(ui, r.rect.center(), motion::out(open), c);
    })
}

/// Drop-down list, with the icon of the app.
pub fn combo(id: impl egui::AsIdSalt) -> egui::ComboBox<'static> {
    let salt = egui::IdSalt::new(&id);
    egui::ComboBox::from_id_salt(id).icon(move |ui, rect, _, open| {
        let v = motion::on(ui.ctx(), ui.scope_id().with((salt, "chevron")), open, motion::BASE);
        chevron(ui, rect.center(), 1.0 - 2.0 * v, P.soft);
    })
}

pub fn stat(ui: &mut Ui, label: &str, value: &str, color: Color32) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(label).size(12.0).color(P.muted));
        ui.label(RichText::new(value).font(theme::mono(20.0)).color(color));
    });
}

/// Label/value rows, values selectable.
pub fn facts(ui: &mut Ui, id: &str, rows: &[(String, String)]) {
    egui::Grid::new(id).num_columns(2).spacing([24.0, 7.0]).show(ui, |ui| {
        for (k, v) in rows {
            ui.label(RichText::new(k).color(P.muted));
            ui.add(egui::Label::new(RichText::new(if v.is_empty() { "--" } else { v }).color(P.text)).wrap());
            ui.end_row();
        }
    });
}

pub fn notice(ui: &mut Ui, color: Color32, text: &str) {
    let id = ui.scope_id().with(("notice", color));
    let e = motion::enter(ui.ctx(), id, motion::BASE);
    let r = motion::arriving(ui, e, -6.0, |ui| egui::Frame::new().fill(color.gamma_multiply(0.10)).stroke(Stroke::new(1.0, color.gamma_multiply(0.35))).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
    })).response.rect;
    // the button may be at the end of a long page and its answer at the top, where nobody sees it
    let (now, pass, open) = (ui.input(|i| i.time), ui.ctx().cumulative_pass_nr(), open_for(ui.ctx()));
    let above = r.bottom() <= ui.clip_rect().top();
    ui.data_mut(|d| {
        // by its words: two of the same colour on a page are not one that changes
        let was = d.get_temp::<u64>(id.with(text));
        d.insert_temp(id.with(text), pass);
        if was.is_some_and(|w| w + 2 >= pass) {
            return;
        }
        // words that change all the time are a progress and not an answer
        let last = d.get_temp::<f64>(id.with("last"));
        d.insert_temp(id.with("last"), now);
        if last.is_none_or(|l| now - l > 1.0) && above && open > 0.5 {
            d.insert_temp(egui::Id::NULL, Toast { text: text.into(), color, until: now + 4.0 + text.chars().count() as f64 / 18.0 });
        }
    });
}
#[derive(Clone, Default)]
struct Toast {
    text: String,
    color: Color32,
    until: f64,
}
/// The last `notice` that came up out of sight, for a moment over the end of `over`. The app calls it after the page.
pub fn toast(ctx: &egui::Context, over: egui::Rect) {
    let Some(t) = ctx.data(|d| d.get_temp::<Toast>(egui::Id::NULL)) else { return };
    let left = t.until - ctx.input(|i| i.time);
    let id = egui::Id::unique("dh-toast");
    let e = motion::on(ctx, id.with("in"), left > 0.0, motion::BASE);
    if left <= 0.0 && e <= 0.0 {
        return ctx.data_mut(|d| _ = d.remove_temp::<Toast>(egui::Id::NULL));
    }
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    let at = over.center_bottom() - vec2(0.0, 26.0 - 8.0 * (1.0 - e));
    let r = egui::Area::new(id).order(egui::Order::Foreground).pivot(egui::Align2::CENTER_BOTTOM).fixed_pos(at).show(ctx, |ui| {
        ui.multiply_opacity(e);
        egui::Frame::new().fill(P.raised).stroke(Stroke::new(1.0, t.color.gamma_multiply(0.6))).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(16, 11)).show(ui, |ui| {
            ui.set_max_width((over.width() - 80.0).min(560.0));
            ui.add(egui::Label::new(RichText::new(&t.text).color(t.color)).wrap().selectable(false));
        });
    }).response.interact(Sense::click());
    if r.clicked() {
        ctx.data_mut(|d| d.insert_temp(egui::Id::NULL, Toast { until: 0.0, ..t }));
    }
}

pub fn bar(ui: &mut Ui, frac: f32, color: Color32, width: f32) {
    let (r, res) = ui.allocate_exact_size(vec2(width, 4.0), Sense::hover());
    ui.painter().rect_filled(r, 2.0, P.line);
    let (id, goal) = (res.id.with("bar"), frac.clamp(0.0, 1.0));
    // a sensor that wobbles would keep the graphics card drawing for nothing
    let last = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(goal);
    let shown = motion::to(ui.ctx(), id.with("to"), goal, if (goal - last).abs() > 0.02 { motion::SLOW } else { 0.0 });
    ui.data_mut(|d| d.insert_temp(id, shown));
    let mut f = r;
    f.set_width(r.width() * shown);
    ui.painter().rect_filled(f, 2.0, color);
}

/// Work on another thread; the window repaints when it ends.
pub struct Job<T>(Option<mpsc::Receiver<T>>);

impl<T> Default for Job<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Send + 'static> Job<T> {
    pub fn start(&mut self, ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) {
        struct Wake(egui::Context);
        impl Drop for Wake {
            fn drop(&mut self) {
                self.0.request_repaint_of(egui::ViewportId::ROOT); // the plain one goes to the window being drawn now
            }
        }
        let (tx, rx) = mpsc::channel();
        let wake = Wake(ctx.clone());
        std::thread::spawn(move || {
            let _wake = wake; // last, also when the work died: the frame it asks for already sees how it ended
            let tx = tx;
            let _ = tx.send(work());
        });
        self.0 = Some(rx);
    }
    pub fn running(&self) -> bool {
        self.0.is_some()
    }
    /// `Some(Err(()))` when the thread died without an answer.
    pub fn poll(&mut self) -> Option<Result<T, ()>> {
        match self.0.as_ref()?.try_recv() {
            Ok(v) => {
                self.0 = None;
                Some(Ok(v))
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.0 = None;
                Some(Err(()))
            }
        }
    }
}

/// A window of Windows to choose files or a folder. It opens on its own thread, over DarkHub, which goes on drawing.
pub struct Ask<T>(Job<Option<T>>);
impl<T> Default for Ask<T> {
    fn default() -> Self {
        Self(Job::default())
    }
}
impl<T: Send + 'static> Ask<T> {
    /// `f` gets the dialog to fill in: `|d| d.add_filter("ISO", &["iso"]).pick_file()`. Does nothing while one is open.
    pub fn open(&mut self, ctx: &egui::Context, f: impl FnOnce(rfd::FileDialog) -> Option<T> + Send + 'static) {
        if !self.0.running() {
            self.0.start(ctx, || f(file_dialog()));
        }
    }
    pub fn running(&self) -> bool {
        self.0.running()
    }
    /// What was chosen, once. Closing the dialog without choosing says nothing.
    pub fn poll(&mut self) -> Option<T> {
        self.0.poll()?.ok()?
    }
}
/// Over the window of DarkHub. Only for a thread that is not the window's: it waits for the person.
pub fn file_dialog() -> rfd::FileDialog {
    use raw_window_handle::*;
    struct Main(std::num::NonZeroIsize);
    impl HasWindowHandle for Main {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Ok(unsafe { WindowHandle::borrow_raw(Win32WindowHandle::new(self.0).into()) })
        }
    }
    impl HasDisplayHandle for Main {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::windows())
        }
    }
    let d = rfd::FileDialog::new();
    match std::num::NonZeroIsize::new(crate::sys::window()) {
        Some(h) => d.set_parent(&Main(h)),
        None => d,
    }
}

/// Set by `quit`: closing must not go to the notification area.
pub static QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn quit(ctx: &egui::Context) {
    QUIT.store(true, std::sync::atomic::Ordering::Relaxed);
    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
}

/// A question or form over the page.
pub fn modal(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    motion::modal(ctx, id);
    egui::Modal::new(id).backdrop_color(Color32::TRANSPARENT).frame(egui::Frame::popup(&ctx.global_style()).corner_radius(14).inner_margin(20))
}

/// Question before something that cannot be undone. `Some(true)` = go ahead, `Some(false)` = closed.
pub fn confirm(ctx: &egui::Context, t: &crate::i18n::I18n, id: &str, question: &str, text: &str, action: &str) -> Option<bool> {
    let m = modal(ctx, egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(420.0);
        section(ui, question);
        ui.label(text);
        ui.add_space(8.0);
        ui.horizontal(|ui| (danger(ui, action, true).clicked(), button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
    });
    let (yes, no) = m.inner;
    if yes { Some(true) } else { (no || m.should_close()).then_some(false) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn controls_change_what_they_should_and_only_that() {
        let mut h = Harness::builder().build_ui_state(
            |ui, s: &mut (bool, u8, u8, u8)| {
                motion::set(ui.ctx(), motion::Level::Full);
                check(ui, &mut s.0, "check");
                for n in 0..2 {
                    radio(ui, &mut s.1, n, format!("radio {n}"));
                    choice(ui, &mut s.2, n, format!("choice {n}"));
                }
                tabs(ui, &mut s.3, &[(0, "tab 0"), (1, "tab 1")]);
            },
            (false, 0, 0, 0),
        );
        crate::theme::install(&h.ctx);
        h.step();
        for (name, want) in [("check", (true, 0, 0, 0)), ("radio 1", (true, 1, 0, 0)), ("radio 1", (true, 1, 0, 0)), ("choice 1", (true, 1, 1, 0)), ("tab 1", (true, 1, 1, 1)), ("check", (false, 1, 1, 1))] {
            h.get_by_label(name).click();
            for _ in 0..3 {
                h.step();
            }
            assert_eq!(*h.state(), want, "{name}");
        }
    }

    /// The button at the end of a long page, the answer at its top.
    #[test]
    fn an_answer_out_of_sight_shows_for_a_moment() {
        let mut h = Harness::builder().with_size(vec2(600.0, 300.0)).build_ui_state(
            |ui, said: &mut Option<String>| {
                motion::set(ui.ctx(), motion::Level::Full);
                set_here(ui.ctx(), Here { id: "settings", icon: "Bug", tint: P.text });
                let r = ui.max_rect();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    notice(ui, P.ok, "always there");
                    notice(ui, P.ok, "and this one");
                    if let Some(s) = said {
                        notice(ui, P.ok, s);
                    }
                    ui.add_space(1200.0);
                    if button(ui, "ask", true).clicked() {
                        *said = Some("the answer".into());
                    }
                });
                toast(ui.ctx(), r);
            },
            None,
        );
        crate::theme::install(&h.ctx);
        h.run_steps(40);
        h.get_by_label("ask").scroll_to_me();
        h.run_steps(40);
        h.run_steps(120);
        assert_eq!((h.query_all_by_label("always there").count(), h.query_all_by_label("and this one").count()), (1, 1), "what was already there says nothing again");
        h.get_by_label("ask").click();
        h.run_steps(5);
        let seen = |h: &Harness<'_, Option<String>>| h.query_all_by_label("the answer").filter(|n| h.ctx.content_rect().contains_rect(n.rect())).count();
        assert_eq!(seen(&h), 1, "the answer is in sight");
        h.run_steps(60 * 8);
        assert_eq!(seen(&h), 0, "and goes away");
    }
}
