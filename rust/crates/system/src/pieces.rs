//! What the pages setup, PowerShell and DarkOS draw in the same way, on top of the pieces of the core.
use dh_core::theme::{self, P};
use dh_core::{motion, ui};
use eframe::egui::{self, Align, Color32, FontId, Key, Label, Layout, PointerButton, Rect, Response, RichText, Role, Sense, Shape, Stroke, TextureId, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};

/// The number in a sentence that has one form for one and another for many.
pub fn many(n: usize, one: &str, more: &str) -> String {
    (if n == 1 { one } else { more }).replace("{n}", &n.to_string())
}

/// A card to click. Over 100 points tall: the icon above the words, and once more, large and barely there, in the corner.
#[derive(Clone, Copy)]
pub struct Card<'a> {
    pub icon: &'static str,
    pub tint: Color32,
    pub name: &'a str,
    pub line: &'a str,
    /// Of the line, when it says how something is.
    pub tone: Option<Color32>,
    /// How much of it is done, around the icon.
    pub share: Option<f32>,
    /// At the top right.
    pub mark: Option<(&'a str, Color32)>,
    /// Chosen.
    pub on: bool,
    pub busy: bool,
    /// Only says how something is: a click would do nothing, so it does not light up either.
    pub still: bool,
    pub tall: f32,
}
impl<'a> Card<'a> {
    pub fn new(icon: &'static str, tint: Color32, name: &'a str, line: &'a str) -> Self {
        Self { icon, tint, name, line, tone: None, share: None, mark: None, on: false, busy: false, still: false, tall: 58.0 }
    }
}

pub fn card(ui: &mut Ui, c: Card) -> Response {
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), c.tall), if c.still { Sense::hover() } else { Sense::click() });
        let (enabled, mark) = (ui.is_enabled(), c.mark.map_or("", |m| m.0));
        resp.widget_info(|| WidgetInfo::selected(if c.still { Role::Label } else { Role::Button }, enabled, c.on, format!("{}. {} {mark}", c.name, c.line)));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let hot = if c.still {
            ui.painter().add(ui::plate(r, P.card, P.line));
            0.0
        } else {
            ui::surface(ui, r, &resp, c.tint, c.on)
        };
        let stacked = c.tall > 100.0;
        let size = if stacked { 46.0 } else { (c.tall - 24.0).min(46.0) };
        let g = Rect::from_min_size(pos2(r.left() + 14.0, if stacked { r.top() + 13.0 } else { r.center().y - size / 2.0 }), Vec2::splat(size));
        if stacked {
            let mut far = ui.new_child(UiBuilder::new().id_salt("echo").max_rect(r));
            far.shrink_clip_rect(r.shrink(1.0));
            ui::icon_at(&far, c.icon, pos2(r.right() - 34.0, r.bottom() - 26.0), 92.0, c.tint.gamma_multiply(0.05 + 0.04 * hot));
        }
        let mut inside = ui.new_child(UiBuilder::new().id_salt("card").max_rect(g).layout(Layout::left_to_right(Align::Center)));
        if c.busy {
            inside.add_space((size - 18.0) / 2.0);
            ui::spinner(&mut inside);
        } else if c.share.is_some() {
            ui::ring(&mut inside, size, c.share, c.tint, c.name, "");
            ui::icon_lit(ui, c.icon, g.center(), size * 0.44, c.tint, hot);
        } else {
            ui::glyph_at(ui, c.icon, c.tint, g, hot);
        }
        let mut right = r.right() - 14.0;
        if let Some((s, color)) = c.mark {
            let m = ui::text_in(ui, s, theme::medium(11.0), color, r.width() - size - 40.0, 1);
            let at = if stacked { pos2(right - 2.0 - m.size().x, r.top() + 14.0) } else { pos2(right - m.size().x, r.center().y - m.size().y / 2.0) };
            if !stacked {
                right = at.x - 8.0;
            }
            ui.painter().galley(at, m, color);
        }
        let x = if stacked { g.left() + 1.0 } else { g.right() + 11.0 };
        let wide = if stacked { r.width() - 28.0 } else { right - x };
        let tone = c.tone.unwrap_or_else(|| ui::quiet(hot));
        let name = ui::text_in(ui, c.name, theme::semibold(if stacked { 14.5 } else { 13.0 }), P.strong, wide, 1);
        let line = ui::text_in(ui, c.line, FontId::proportional(if stacked { 12.0 } else { 11.5 }), tone, wide, 1);
        let y = if stacked { g.bottom() + 8.0 } else { r.center().y - (name.size().y + 2.0 + line.size().y) / 2.0 };
        let (below, cut) = (y + name.size().y + 2.0, line.elided || name.elided);
        ui.painter().galley(pos2(x, y), name, P.strong);
        ui.painter().galley(pos2(x, below), line, tone);
        if cut { resp.on_hover_text(format!("{}\n{}", c.name, c.line)) } else { resp }
    })
}

/// The first thing of a page: how it is, in a ring, and what to do about it. `ring`: how much and the words inside;
/// nothing yet while it is being read. The buttons go under the words.
pub fn hero(ui: &mut Ui, tint: Color32, icon: &'static str, ring: Option<(f32, &str)>, title: &str, line: &str, actions: impl FnOnce(&mut Ui)) {
    const TALL: f32 = 126.0;
    motion::staged(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        ui::glow(ui, r.shrink(1.0), r.left_center() + vec2(66.0, 0.0), 300.0, tint, 0.11);
        let dial = Rect::from_center_size(pos2(r.left() + 66.0, r.center().y), Vec2::splat(98.0));
        match ring {
            Some((share, text)) => _ = ui::ring(&mut ui.new_child(UiBuilder::new().id_salt("ring").max_rect(dial)), 98.0, Some(share), tint, title, text),
            None => ui::glyph_at(ui, icon, tint, dial.shrink(8.0), 0.0),
        }
        let mut ui = ui.new_child(UiBuilder::new().id_salt("words").max_rect(Rect::from_min_max(pos2(dial.right() + 18.0, r.top() + 17.0), r.max - vec2(16.0, 8.0))));
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.add(Label::new(RichText::new(title).font(theme::display(18.0)).color(P.strong)).truncate());
        let wide = ui.available_width();
        let g = ui::text_in(&ui, line, FontId::proportional(12.5), P.muted, wide, 1);
        let cut = g.elided;
        let said = ui.add(Label::new(g));
        if cut {
            said.on_hover_text(line);
        }
        ui.add_space(8.0);
        ui.horizontal(actions);
    });
}

/// Header of a view inside a page: `ui::page` with the way back before it. True: back.
pub fn inner(ui: &mut Ui, back: &str, title: &str, sub: &str, actions: impl FnOnce(&mut Ui)) -> bool {
    ui.horizontal_top(|ui| {
        let r = ui.allocate_ui_with_layout(vec2(30.0, 52.0), Layout::left_to_right(Align::Center), |ui| ui::icon_button(ui, "ArrowLeft", back).clicked()).inner;
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui::page(ui, title, sub, actions);
        });
        r
    }).inner
}
/// The keys that mean "back", when nothing else is waiting for them.
pub fn goes_back(ui: &Ui) -> bool {
    !egui::Popup::is_any_open(ui.ctx()) && ui.input(|i| i.pointer.button_pressed(PointerButton::Extra1) || i.key_pressed(Key::Escape)) && !ui.ctx().egui_wants_keyboard_input()
}
/// To the top of the page, with the margin above the header: first thing when the view changes.
pub fn to_top(ui: &Ui) {
    let top = Rect::from_min_size(ui.cursor().min - vec2(0.0, 24.0), Vec2::splat(1.0));
    ui.scroll_to_rect_animation(top, Some(Align::TOP), egui::style::ScrollAnimation::none());
}

/// A card for lines: they reach almost to its edges.
pub fn group<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    motion::staged(ui, |ui| {
        let back = ui.painter().add(Shape::Noop);
        let r = egui::Frame::new().inner_margin(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            add(ui)
        });
        ui.painter().set(back, ui::plate(r.response.rect, P.card, P.line));
        r.inner
    })
}

/// The icon that a program brings, or its first letter in a hue of its own: read faster than one icon on every line.
pub fn face(ui: &Ui, icon: Option<TextureId>, name: &str, r: Rect) {
    let round = r.height() * 0.28;
    if let Some(t) = icon {
        ui.painter().rect(r, round, P.raised.gamma_multiply(0.7), Stroke::new(1.0, P.line), egui::StrokeKind::Inside);
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        ui.painter().image(t, Rect::from_center_size(r.center(), r.size() * 0.66), all, Color32::WHITE);
        return;
    }
    let hues = [P.teal, P.sky, P.violet, P.peach, P.rose, P.lime];
    let tint = hues[name.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) % hues.len()];
    let first: String = name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase().collect();
    ui.painter().rect(r, round, P.bg.lerp_to_gamma(tint, 0.13), Stroke::new(1.0, tint.gamma_multiply(0.35)), egui::StrokeKind::Inside);
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, first, theme::display(r.height() * 0.46), tint);
}

/// Whether something is ticked, as a round mark: `on` is animated, `hot` as `ui::surface` gives it.
pub fn tick(ui: &Ui, c: egui::Pos2, on: f32, hot: f32) {
    let p = ui.painter();
    p.circle(c, 9.5, P.bg.gamma_multiply(0.6).lerp_to_gamma(P.corona, on), Stroke::new(1.3, P.line_strong.lerp_to_gamma(P.soft, hot).lerp_to_gamma(P.corona, on)));
    if on > 0.0 {
        ui::icon_at(ui, "Check", c, 12.0 * on, P.ink);
    } else if hot > 0.0 {
        ui::icon_at(ui, "Plus", c, 11.0, P.strong.gamma_multiply(hot));
    }
}

/// Something that needs the person, with the button that solves it. True: clicked.
pub fn alert(ui: &mut Ui, icon: &'static str, tone: Color32, title: &str, line: &str, button_icon: &'static str, button: &str) -> bool {
    let r = motion::staged(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, tone.gamma_multiply(0.45)));
        ui::glow(ui, r.shrink(1.0), r.left_center() + vec2(34.0, 0.0), 260.0, tone, 0.10);
        ui::glyph_at(ui, icon, tone, Rect::from_center_size(r.left_center() + vec2(34.0, 0.0), Vec2::splat(38.0)), 0.0);
        let mut ui = ui.new_child(UiBuilder::new().id_salt("alert").max_rect(r.with_min_x(r.left() + 64.0).shrink2(vec2(12.0, 4.0))).layout(Layout::left_to_right(Align::Center)));
        let hit = ui::at_right(&mut ui, |ui| ui::act(ui, button_icon, button, true).clicked());
        ui::lines(&mut ui, title, line);
        hit
    });
    ui.add_space(4.0);
    r
}

/// Everything that a program said, newest at the bottom.
pub fn log(ui: &mut Ui, id: &str, l: &[String], height: f32) {
    let row = ui.text_style_height(&egui::TextStyle::Body);
    egui::ScrollArea::both().id_salt(id).max_height(height).auto_shrink([false, true]).stick_to_bottom(true).show_rows(ui, row, l.len(), |ui, r| {
        for s in &l[r] {
            ui.add(Label::new(RichText::new(s).font(theme::mono(12.0)).color(P.soft)).extend());
        }
    });
}
