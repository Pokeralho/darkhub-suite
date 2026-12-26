//! What Security, Real time and Maintenance are drawn with, on top of the common pieces.
use crate::Msg;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::work::{Out, Stream};
use dh_core::{motion, ui};
use eframe::egui::{self, Align, Color32, FontId, Key, Layout, Margin, PointerButton, Rect, Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};

/// Something read on another thread: what it said last stays on screen while it is read again.
pub struct Known<T> {
    value: Option<T>,
    job: Stream<T>,
    stale: bool,
    lost: bool,
}
impl<T> Default for Known<T> {
    fn default() -> Self {
        Self { value: None, job: Stream::default(), stale: true, lost: false }
    }
}
impl<T: Send + 'static> Known<T> {
    /// On every frame that shows it. `read` may send twice, first what it was the last time: the later one stays.
    pub fn keep(&mut self, ctx: &egui::Context, read: impl FnOnce(&Out<T>) + Send + 'static) {
        let was = self.job.running();
        if let Some(v) = self.job.poll().pop() {
            self.value = Some(v);
        }
        self.lost |= was && !self.job.running() && self.job.died();
        if self.stale && !self.job.running() {
            (self.stale, self.lost) = (false, false);
            self.job.start(ctx, read);
        }
    }
    /// Something changed it.
    pub fn again(&mut self) {
        self.stale = true;
    }
    pub fn get(&self) -> Option<&T> {
        self.value.as_ref()
    }
    /// For what was just changed here, so that the screen does not wait for the next reading.
    pub fn get_mut(&mut self) -> Option<&mut T> {
        self.value.as_mut()
    }
    pub fn set(&mut self, v: T) {
        self.value = Some(v);
    }
    pub fn reading(&self) -> bool {
        self.stale || self.job.running()
    }
    /// The reading ended by an error of its own.
    pub fn lost(&self) -> bool {
        self.lost
    }
}

/// Header of a part inside a page: the way back, then its icon, name, line and actions. True: back.
pub fn inner(ui: &mut Ui, t: &I18n, icon: &'static str, title: &str, sub: &str, actions: impl FnOnce(&mut Ui)) -> bool {
    let here = ui::here(ui.ctx());
    ui::set_here(ui.ctx(), ui::Here { icon, ..here });
    ui.horizontal_top(|ui| {
        let r = ui.allocate_ui_with_layout(vec2(30.0, 52.0), Layout::left_to_right(Align::Center), |ui| ui::icon_button(ui, "ArrowLeft", t.tx("Voltar", "Back")).clicked()).inner;
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui::page(ui, title, sub, actions);
        });
        r
    }).inner | goes_back(ui)
}
/// The key and the button of the mouse that go back, when they are not for something else.
fn goes_back(ui: &Ui) -> bool {
    !egui::Popup::is_any_open(ui.ctx()) && ui.ctx().memory(|m| m.top_modal_layer().is_none()) && ui.input(|i| i.pointer.button_pressed(PointerButton::Extra1) || i.key_pressed(Key::Escape)) && !ui.ctx().egui_wants_keyboard_input()
}
/// Another part opened: it starts at its top.
pub fn to_top(ui: &Ui) {
    let top = Rect::from_min_size(ui.cursor().min - vec2(0.0, 24.0), Vec2::splat(1.0));
    ui.scroll_to_rect_animation(top, Some(Align::TOP), egui::style::ScrollAnimation::none());
}

/// Lines that belong together, on one plate.
pub fn group<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    motion::staged(ui, |ui| {
        let back = ui.painter().add(egui::Shape::Noop);
        let r = egui::Frame::new().inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            add(ui)
        });
        ui.painter().set(back, ui::plate(r.response.rect, P.card, P.line));
        r.inner
    })
}

/// A line of a group: what it is at the left, how it is and what can be done at the right. It is not a button itself.
pub fn line(ui: &mut Ui, icon: &'static str, tint: Color32, name: &str, about: &str, right: impl FnOnce(&mut Ui)) {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), 50.0));
    let inside = UiBuilder::new().id_salt(("line", name)).max_rect(r.shrink2(vec2(10.0, 2.0))).layout(Layout::left_to_right(Align::Center));
    let mut ui = ui.new_child(inside);
    ui::at_right(&mut ui, right);
    ui::glyph(&mut ui, icon, tint, 34.0);
    ui.add_space(4.0);
    ui::lines(&mut ui, name, about);
}

/// How something is, large, with what can be done about it at the right. `art`: 62 points of it, a glyph or a ring.
pub fn state(ui: &mut Ui, tint: Color32, art: impl FnOnce(&mut Ui), title: &str, about: &str, right: impl FnOnce(&mut Ui)) {
    motion::staged(ui, |ui| {
        let (_, r) = ui.allocate_space(vec2(ui.available_width(), 98.0));
        ui.painter().add(ui::plate(r, P.card, P.line));
        ui::glow(ui, r.shrink(1.0), pos2(r.left() + 50.0, r.center().y), 260.0, tint, 0.10);
        let mut ui = ui.new_child(UiBuilder::new().id_salt("state").max_rect(r.shrink2(vec2(18.0, 8.0))).layout(Layout::left_to_right(Align::Center)));
        ui::at_right(&mut ui, right);
        art(&mut ui);
        ui.add_space(10.0);
        words(&mut ui, title, about);
    });
}
/// The usual `art`.
pub fn sign(icon: &'static str, tint: Color32) -> impl FnOnce(&mut Ui) {
    move |ui| {
        ui::glyph(ui, icon, tint, 62.0);
    }
}
/// A title and up to two lines about it, in the middle of the height.
fn words(ui: &mut Ui, title: &str, about: &str) {
    let wide = ui.available_width();
    let a = ui::text_in(ui, title, theme::display(17.0), P.strong, wide, 1);
    let b = ui::text_in(ui, about, FontId::proportional(12.5), P.muted, wide, 3);
    let gap = if about.is_empty() { 0.0 } else { 4.0 };
    let tall = a.size().y + if about.is_empty() { 0.0 } else { b.size().y + gap };
    let (r, resp) = ui.allocate_exact_size(vec2(wide, tall), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{title}. {about}")));
    let y = a.size().y + gap;
    let cut = a.elided || b.elided;
    ui.painter().galley(r.min, a, P.strong);
    if !about.is_empty() {
        ui.painter().galley(r.min + vec2(0.0, y), b, P.muted);
    }
    if cut {
        resp.on_hover_text(format!("{title}\n{about}"));
    }
}

/// The answer of the last action, until it is closed or another one comes.
pub fn said(ui: &mut Ui, t: &I18n, msg: &mut Msg) {
    let Some((ok, text)) = &msg else { return };
    let (c, icon) = if *ok { (P.ok, "CheckCircle2") } else { (P.bad, "AlertTriangle") };
    let e = motion::enter(ui.ctx(), ui.scope_id().with(("said", text)), motion::BASE);
    let mut close = false;
    motion::arriving(ui, e, -6.0, |ui| {
        egui::Frame::new().fill(c.gamma_multiply(0.10)).stroke(Stroke::new(1.0, c.gamma_multiply(0.35))).corner_radius(10).inner_margin(Margin::symmetric(12, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| close = ui::icon_button(ui, "X", t.tx("Fechar aviso", "Close message")).clicked());
                ui::icon(ui, icon, 16.0, c);
                ui.add(egui::Label::new(RichText::new(text).color(c)).wrap());
            });
        });
    });
    ui.add_space(8.0);
    if close {
        *msg = None;
    }
}

/// Something wrong and the button that solves it. `None`: no button.
pub fn warn(ui: &mut Ui, title: &str, about: &str, fix: Option<(&'static str, &str, bool)>) -> bool {
    motion::staged(ui, |ui| {
        let (_, r) = ui.allocate_space(vec2(ui.available_width(), 62.0));
        ui.painter().add(ui::plate(r, P.card.lerp_to_gamma(P.warn, 0.06), P.warn.gamma_multiply(0.45)));
        let mut ui = ui.new_child(UiBuilder::new().id_salt("warn").max_rect(r.shrink2(vec2(16.0, 6.0))).layout(Layout::left_to_right(Align::Center)));
        let mut go = false;
        if let Some((icon, text, enabled)) = fix {
            ui::at_right(&mut ui, |ui| go = ui::act(ui, icon, text, enabled).clicked());
        }
        ui::glyph(&mut ui, "AlertTriangle", P.warn, 36.0);
        ui.add_space(6.0);
        ui::lines(&mut ui, title, about);
        go
    })
}

/// One of a few ways, as a card: the chosen one stays lit. `mark` says how it is.
pub fn way(ui: &mut Ui, on: bool, icon: &'static str, tint: Color32, name: &str, small: &str, about: &str, mark: Option<(&str, Color32)>, enabled: bool) -> Response {
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 118.0), if enabled { Sense::click() } else { Sense::hover() });
        let word = mark.map_or("", |m| m.0);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, format!("{name}. {about} {word}")));
        let hot = ui::surface(ui, r, &resp, tint, on);
        let g = Rect::from_center_size(pos2(r.left() + 32.0, r.top() + 32.0), Vec2::splat(38.0));
        ui::glyph_at(ui, icon, if enabled || on { tint } else { P.faint }, g, if on { 1.0 } else { hot });
        let mut right = r.right() - 14.0;
        if let Some((s, c)) = mark {
            let b = ui::text_in(ui, s, theme::medium(10.5), c, 110.0, 1);
            let at = Rect::from_min_size(pos2(right - b.size().x - 12.0, r.top() + 12.0), b.size() + vec2(12.0, 5.0));
            ui.painter().rect_filled(at, 6.0, c.gamma_multiply(0.13));
            right = at.left() - 6.0;
            ui.painter().galley(at.min + vec2(6.0, 2.5), b, c);
        }
        let left = g.right() + 10.0;
        let a = ui::text_in(ui, name, theme::semibold(13.5), P.strong, (if small.is_empty() { right } else { right.max(r.right() - 70.0) }) - left, 1);
        let y = if small.is_empty() { g.center().y - a.size().y / 2.0 } else { r.top() + 14.0 };
        ui.painter().galley(pos2(left, y), a, P.strong);
        if !small.is_empty() {
            let s = ui::text_in(ui, small, theme::mono(11.0), P.soft, r.right() - 14.0 - left, 1);
            ui.painter().galley(pos2(left, r.top() + 34.0), s, P.soft);
        }
        let quiet = ui::quiet(hot);
        let b = ui::text_in(ui, about, FontId::proportional(12.0), quiet, r.width() - 28.0, 3);
        ui.painter().galley(pos2(r.left() + 14.0, r.top() + 62.0), b, quiet);
        resp
    })
}

/// A small thing of a list with a way to take it out: a folder, a word. True: out.
pub fn chip(ui: &mut Ui, icon: &'static str, text: &str, full: &str, out: &str) -> (Response, bool) {
    let g = ui::text_in(ui, text, theme::medium(12.0), P.text, 260.0, 1);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 64.0, 32.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, full));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.contains_pointer() || resp.has_focus(), motion::FAST);
    let edge = if resp.has_focus() { P.corona } else { P.line_strong.lerp_to_gamma(P.faint, hot) };
    ui.painter().rect(r, 16.0, P.raised.lerp_to_gamma(P.line_strong, 0.25 * hot), Stroke::new(1.0, edge), StrokeKind::Inside);
    ui::icon_at(ui, icon, pos2(r.left() + 18.0, r.center().y), 14.0, ui::here(ui.ctx()).tint);
    ui.painter().galley(pos2(r.left() + 32.0, r.center().y - g.size().y / 2.0), g, P.text);
    let x = ui.interact(Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), Vec2::splat(24.0)), resp.id.with("out"), Sense::click());
    x.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{out}: {full}")));
    if x.hovered() || x.has_focus() {
        ui.painter().circle_filled(x.rect.center(), 10.0, P.line_strong);
    }
    ui::icon_at(ui, "X", x.rect.center(), 11.0, if x.hovered() || x.has_focus() { P.strong } else { P.muted });
    let gone = x.on_hover_text(out).clicked();
    (resp.on_hover_text(full), gone)
}

/// Chips that wrap to the next line.
pub fn chips(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        add(ui);
    });
}

/// What happened, newest first: a heading for each day and a line from each moment to the next one. `each` gives the icon, its color,
/// the name and what else there is to say; `right` draws at the left of the hour.
pub fn timeline<T>(ui: &mut Ui, t: &I18n, l: &[T], at: impl Fn(&T) -> i64, each: impl Fn(&T) -> (&'static str, Color32, String, String), mut right: impl FnMut(&mut Ui, &T)) {
    let local = |ms| chrono::TimeZone::timestamp_millis_opt(&chrono::Local, ms).single();
    let day = |x: &T| local(at(x)).map(|d| d.date_naive());
    let today = chrono::Local::now().date_naive();
    for (n, x) in l.iter().enumerate() {
        if n == 0 || day(&l[n - 1]) != day(x) {
            if n > 0 {
                ui.add_space(8.0);
            }
            ui::section(ui, &match day(x) {
                Some(d) if d == today => t.tx("Hoje", "Today").into(),
                Some(d) if d == today - chrono::Duration::days(1) => t.tx("Ontem", "Yesterday").into(),
                d => d.map_or_else(|| "--".into(), |d| d.format("%d/%m/%Y").to_string()),
            });
        }
        let (icon, tint, name, about) = each(x);
        let (_, r) = ui.allocate_space(vec2(ui.available_width(), 46.0));
        if l.get(n + 1).is_some_and(|y| day(y) == day(x)) {
            let c = pos2(r.left() + 25.0, r.center().y);
            ui.painter().line_segment([c + vec2(0.0, 18.0), c + vec2(0.0, 29.0 + ui.spacing().item_spacing.y)], Stroke::new(1.5, P.line_strong));
        }
        let mut ui = ui.new_child(UiBuilder::new().id_salt(("moment", n)).max_rect(r.shrink2(vec2(10.0, 2.0))).layout(Layout::left_to_right(Align::Center)));
        ui::at_right(&mut ui, |ui| {
            let hour = local(at(x)).map_or_else(|| "--".into(), |d| d.format("%H:%M").to_string());
            ui.label(RichText::new(hour).font(theme::mono(11.5)).color(P.muted));
            right(ui, x);
        });
        ui::glyph(&mut ui, icon, tint, 30.0);
        ui.add_space(4.0);
        ui::lines(&mut ui, &name, &about);
    }
}

/// `12400` as "12,4 mil": how much, without reading digits.
pub fn many(t: &I18n, n: usize) -> String {
    match n {
        0..10_000 => t.num(n as f64, 0),
        10_000..1_000_000 => format!("{} {}", t.num(n as f64 / 1000.0, 0), t.tx("mil", "thousand")),
        _ => format!("{} {}", t.num(n as f64 / 1e6, 1), t.tx("milhões", "million")),
    }
}

/// How long ago, in words: "hoje às 14:05", "há 3 dias".
pub fn ago(t: &I18n, ms: i64) -> String {
    since(t, ms, chrono::Local::now().naive_local())
}
fn since(t: &I18n, ms: i64, now: chrono::NaiveDateTime) -> String {
    use chrono::TimeZone;
    let Some(d) = chrono::Local.timestamp_millis_opt(ms).single().map(|d| d.naive_local()) else { return "--".into() };
    let hour = d.format("%H:%M");
    match (now.date() - d.date()).num_days() {
        0 => format!("{} {hour}", t.tx("hoje às", "today at")),
        1 => format!("{} {hour}", t.tx("ontem às", "yesterday at")),
        n @ 2..=30 => t.tx("há {n} dias", "{n} days ago").replace("{n}", &n.to_string()),
        _ => format!("{} {}", t.tx("em", "on"), d.format("%d/%m/%Y")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    use std::time::Duration;

    #[test]
    fn the_last_answer_stays_while_it_is_read_again() {
        let ctx = egui::Context::default();
        let mut k = Known::default();
        assert!(k.reading() && k.get().is_none());
        let wait = |k: &mut Known<u8>, v: u8| {
            for _ in 0..200 {
                k.keep(&ctx, move |out| {
                    out.send(v);
                });
                if !k.reading() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("never read");
        };
        wait(&mut k, 1);
        assert_eq!(k.get(), Some(&1));
        k.again();
        assert!(k.reading() && k.get() == Some(&1));
        wait(&mut k, 2);
        assert_eq!((k.get(), k.lost()), (Some(&2), false));
    }

    #[test]
    fn numbers_and_days_in_words() {
        let (pt, en) = (I18n::new(Lang::Pt), I18n::new(Lang::En));
        assert_eq!((many(&pt, 12_400), many(&en, 812), many(&pt, 1_260_000)), ("12 mil".into(), "812".into(), "1,3 milhões".into()));
        let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 25).unwrap().and_hms_opt(10, 0, 0).unwrap();
        let at = |d: i64, h: i64| (now - chrono::Duration::days(d) + chrono::Duration::hours(h)).and_local_timezone(chrono::Local).unwrap().timestamp_millis();
        assert_eq!(since(&pt, at(0, -1), now), "hoje às 09:00");
        assert_eq!(since(&en, at(1, 5), now), "yesterday at 15:00");
        assert_eq!((since(&pt, at(3, 0), now), since(&en, at(60, 0), now)), ("há 3 dias".into(), "on 26/10/2026".into()));
    }
}
