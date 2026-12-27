//! Small pieces that the pages of the services share.
use crate::Say;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{motion, ui};
use eframe::egui::{self, Align, Color32, Id, Layout, PointerButton, Rect, Response, Role, Sense, Stroke, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};

/// One line of a menu.
pub fn item(ui: &mut Ui, icon: &'static str, text: &str) -> bool {
    crate::menu_item(ui, icon, text, true)
}
/// The button with three dots and what it opens.
pub fn dots<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let b = ui::icon_button(ui, "MoreHorizontal", name);
    egui::Popup::menu(&b).show(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui)
    }).map(|r| r.inner)
}

/// What the right button of the mouse opens on `r`.
pub fn context<R>(r: &Response, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    egui::Popup::context_menu(r).show(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui)
    }).map(|r| r.inner)
}

/// A button that stays pressed. The name is read aloud and shown under the mouse.
pub fn toggle(ui: &mut Ui, on: bool, icon: &'static str, name: &str) -> Response {
    let r = ui::pick(ui, on, ui::icon_image(icon, 15.0, if on { P.strong } else { P.soft }));
    crate::named(&r, name);
    r.on_hover_text(name)
}

/// A round button that starts or stops something; `lit` is the one that starts it.
pub fn round(ui: &mut Ui, icon: &'static str, size: f32, enabled: bool, lit: bool, name: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), if enabled { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), enabled && (resp.hovered() || resp.has_focus()), motion::FAST);
    let k = if enabled { 1.0 } else { 0.5 };
    let fill = P.raised.lerp_to_gamma(P.corona, if lit { 0.92 + 0.08 * hot } else { 0.10 + 0.90 * hot });
    ui.painter().circle(r.center(), size / 2.0 - 2.0 + hot, fill.gamma_multiply(k), Stroke::new(1.0, P.line_strong));
    let ink = if lit { P.ink } else { P.text.lerp_to_gamma(P.ink, hot) };
    // the triangle looks centred a little to the right
    ui::icon_at(ui, icon, r.center() + vec2(if icon == "PlayFill" { 1.0 } else { 0.0 }, 0.0), size * 0.42, ink.gamma_multiply(k));
    resp.on_hover_text(name)
}

/// A card that answers as a whole and may have buttons of its own inside. `add` gets how awake it is, 0..1.
pub fn card(ui: &mut Ui, tall: f32, name: &str, on: bool, add: impl FnOnce(&mut Ui, f32)) -> Response {
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::click());
        let enabled = ui.is_enabled();
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
        if ui.is_rect_visible(r) {
            let hot = ui::surface(ui, r, &resp, ui::here(ui.ctx()).tint, on);
            let mut c = ui.new_child(UiBuilder::new().id_salt("card").max_rect(r.shrink2(vec2(14.0, 12.0))).layout(Layout::top_down(Align::Min)));
            add(&mut c, hot);
        }
        resp
    })
}
/// Enter on a card that has the keyboard, or a double click. One click with the mouse only chooses it.
pub fn opened(r: &Response) -> bool {
    if r.clicked_by(PointerButton::Primary) {
        r.request_focus();
    }
    r.double_clicked() || r.clicked() && !r.clicked_by(PointerButton::Primary)
}

/// An eclipse with an icon at the left of a card, name and lines beside it. Returns where the lines ended.
pub fn title(ui: &mut Ui, icon: &'static str, tint: Color32, hot: f32, name: &str, line: &str, mono: bool, room: f32) -> Rect {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    ui::glyph_at(ui, icon, tint, Rect::from_min_size(r.min, Vec2::splat(46.0)), hot);
    let left = r.left() + 58.0;
    let a = ui::text_in(ui, name, theme::semibold(14.5), P.strong, r.right() - room - left, 1);
    let b = ui::text_in(ui, line, if mono { theme::mono(11.5) } else { egui::FontId::proportional(12.0) }, ui::quiet(hot), r.right() - left, 1);
    let top = r.center().y - (a.size().y + 3.0 + b.size().y) / 2.0;
    let y = top + a.size().y + 3.0;
    let end = Rect::from_min_max(pos2(left, top), pos2(left + a.size().x, y - 3.0));
    ui.painter().galley(pos2(left, top), a, P.strong);
    ui.painter().galley(pos2(left, y), b, P.muted);
    end
}

/// A small light and what it means. `None`: not known or quiet, a ring instead of a light. Ends at `right`.
pub fn light(ui: &Ui, right: egui::Pos2, color: Option<Color32>, text: &str) {
    let g = ui::text_in(ui, text, egui::FontId::proportional(11.5), P.muted, 180.0, 1);
    let at = pos2(right.x - g.size().x, right.y - g.size().y / 2.0);
    let c = pos2(at.x - 9.0, right.y);
    match color {
        Some(k) => {
            ui.painter().circle_filled(c, 6.5, k.gamma_multiply(0.18));
            ui.painter().circle_filled(c, 3.5, k)
        }
        None => ui.painter().circle_stroke(c, 3.0, Stroke::new(1.2, P.faint)),
    };
    ui.painter().galley(at, g, P.muted);
}

/// What was done or what went wrong, over the page. Good news leaves by itself.
pub fn said(ui: &mut Ui, t: &I18n, m: &mut Option<Result<Say, Say>>) {
    let Some(r) = m else { return };
    let ok = r.is_ok();
    let s = match r { Ok(s) | Err(s) => s.of(t).to_string() };
    let (now, id) = (ui.input(|i| i.time), Id::unique(("said", &s)));
    let (from, seen) = ui.data(|d| d.get_temp::<(f64, f64)>(id)).unwrap_or((now, now));
    let from = if now - seen > 0.5 { now } else { from };
    ui.data_mut(|d| d.insert_temp(id, (from, now)));
    let (color, icon) = if ok { (P.ok, "CheckCircle2") } else { (P.bad, "AlertCircle") };
    let mut close = ok && now - from > 6.0;
    let e = motion::enter(ui.ctx(), id.with("in"), motion::BASE);
    motion::arriving(ui, e, -6.0, |ui| egui::Frame::new().fill(color.gamma_multiply(0.10)).stroke(Stroke::new(1.0, color.gamma_multiply(0.35))).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui::icon(ui, icon, 16.0, color);
            let wide = ui.available_width() - 40.0;
            ui.allocate_ui_with_layout(vec2(wide, 24.0), Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(&s).color(P.text)).wrap());
            });
            close |= ui::icon_button(ui, "X", t.tx("Fechar o aviso", "Close the notice")).clicked();
        });
    }));
    ui.add_space(4.0);
    if close {
        *m = None;
    } else if ok {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    }
}

/// How long ago it was, from a date written by a server or by DarkHub. Empty when it says nothing.
pub fn ago(t: &I18n, at: &str) -> String {
    let Ok(d) = chrono::DateTime::parse_from_rfc3339(at) else { return String::new() };
    let s = (chrono::Utc::now() - d.with_timezone(&chrono::Utc)).num_seconds();
    let n = |n: i64, pt: &str, en: &str| t.tx(pt, en).replace("{n}", &n.to_string());
    match s {
        ..60 => t.tx("agora", "just now").into(),
        ..3600 => n(s / 60, "há {n} min", "{n} min ago"),
        ..86_400 => n(s / 3600, "há {n} h", "{n} h ago"),
        ..172_800 => t.tx("ontem", "yesterday").into(),
        ..2_592_000 => n(s / 86_400, "há {n} dias", "{n} days ago"),
        _ => day(at),
    }
}
/// The day of the calendar here.
pub fn day(at: &str) -> String {
    here(at, "%d/%m/%Y", "%Y-%m-%d")
}
/// Day and hour here.
pub fn moment(at: &str) -> String {
    here(at, "%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")
}
fn here(at: &str, pt: &str, en: &str) -> String {
    let f = if crate::lang() == dh_core::i18n::Lang::Pt { pt } else { en };
    chrono::DateTime::parse_from_rfc3339(at).map_or(String::new(), |d| d.with_timezone(&chrono::Local).format(f).to_string())
}

/// Something is coming: the same drawing, with its light going around. Still where the person asked for no motion.
pub fn eclipse_waits(ui: &Ui, c: egui::Pos2, r: f32, icon: &'static str, tint: Color32) {
    let p = ui.painter();
    let at = if motion::flows(ui.ctx()) { (ui.input(|i| i.time) * 2.2 % std::f64::consts::TAU) as f32 } else { -2.3 };
    ui::engraving(p, c, r * 1.04, r * 1.9, 110, tint.gamma_multiply(0.8), |q| 0.12 + 0.88 * (0.5 + 0.5 * ((q - c).angle() - at).cos()).powi(3));
    p.circle_filled(c, r, P.bg);
    ui::crescent(p, c, r, r * 0.12, at, tint);
    ui::icon_at(ui, icon, c, (r * 0.78).round(), P.strong);
    if motion::flows(ui.ctx()) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// The drawing of an empty page: rays around a dark disc with what the page is about.
pub fn eclipse(ui: &Ui, c: egui::Pos2, r: f32, icon: &'static str, tint: Color32) {
    let p = ui.painter();
    let from = c + vec2(-0.7, -0.75) * r * 2.0;
    ui::engraving(p, c, r * 1.04, r * 2.05, 110, tint.gamma_multiply(0.75), |at| 1.15 - at.distance(from) / (r * 3.6));
    p.circle_filled(c, r, P.bg);
    ui::crescent(p, c, r, r * 0.12, -2.3, tint);
    ui::icon_at(ui, icon, c, (r * 0.78).round(), P.strong);
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn how_long_ago() {
        let t = I18n::new(Lang::Pt);
        let at = |s: i64| (chrono::Utc::now() - chrono::Duration::seconds(s)).to_rfc3339();
        for (s, want) in [(5, "agora"), (125, "há 2 min"), (7300, "há 2 h"), (100_000, "ontem"), (300_000, "há 3 dias")] {
            assert_eq!(ago(&t, &at(s)), want);
        }
        assert_eq!(ago(&t, ""), "", "never");
        assert!(ago(&t, &at(9_000_000)).contains('/'), "a date when it was long ago");
        assert_eq!(ago(&t, &at(-90)), "agora", "the clock of the server may be ahead");
    }
}
