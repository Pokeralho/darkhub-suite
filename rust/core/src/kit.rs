//! The pieces a page is made of: header, tiles, numbers, lists, empty states. Re-exported by `ui`.
use crate::motion;
use crate::theme::{self, P};
use crate::ui::{act, chevron, icon_at, icon_lit, notice, tabs_with};
use crate::{i18n::I18n, nav};
use eframe::egui::{self, layers::ShapeIdx, Align, Align2, Color32, FontId, Id, Layout, Margin, Mesh, Pos2, Rect, Response, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};

/// The tool on screen: headers take their icon and hue from it.
#[derive(Clone, Copy)]
pub struct Here {
    pub id: &'static str,
    pub icon: &'static str,
    pub tint: Color32,
}
pub fn set_here(ctx: &egui::Context, here: Here) {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| {
        if d.get_temp::<Here>(Id::NULL).is_none_or(|h| h.id != here.id) {
            d.insert_temp(Id::NULL, Opened(now));
        }
        d.insert_temp(Id::NULL, here);
    });
}
#[derive(Clone)]
struct Opened(f64);
/// For how long the page on screen is there, in seconds.
pub fn open_for(ctx: &egui::Context) -> f64 {
    let now = ctx.input(|i| i.time);
    now - ctx.data(|d| d.get_temp::<Opened>(Id::NULL)).map_or(now, |o| o.0)
}
pub fn here(ctx: &egui::Context) -> Here {
    ctx.data(|d| d.get_temp(Id::NULL)).unwrap_or(Here { id: "", icon: "DarkHubMark", tint: P.corona })
}

/// The language of the app, for the few words that a control has of its own.
pub fn set_words(ctx: &egui::Context, t: &I18n) {
    ctx.data_mut(|d| d.insert_temp(Id::NULL, t.clone()));
}
fn words(ctx: &egui::Context) -> I18n {
    ctx.data(|d| d.get_temp(Id::NULL)).unwrap_or_else(|| I18n::new(crate::i18n::Lang::of_windows()))
}

/// Text that ends in "..." after `rows` lines.
pub fn text_in(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width.max(8.0));
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    ui.painter().layout_job(job)
}

/// Light on a surface around `at`; it fades before the rounded corners.
pub fn glow(ui: &Ui, r: Rect, at: Pos2, reach: f32, tint: Color32, power: f32) {
    if power <= 0.0 {
        return;
    }
    let (cols, lines) = ((r.width() / 22.0).clamp(4.0, 60.0) as u32, (r.height() / 14.0).clamp(4.0, 30.0) as u32);
    let mut m = Mesh::default();
    for y in 0..=lines {
        for x in 0..=cols {
            let p = r.lerp_inside(vec2(x as f32 / cols as f32, y as f32 / lines as f32));
            let corner = (x == 0 || x == cols) && (y == 0 || y == lines);
            let near = if corner { 0.0 } else { (1.0 - p.distance(at) / reach).max(0.0) };
            m.colored_vertex(p, tint.gamma_multiply(power * near * near));
            if x > 0 && y > 0 {
                let i = y * (cols + 1) + x;
                m.add_triangle(i, i - 1, i - cols - 1);
                m.add_triangle(i - 1, i - cols - 1, i - cols - 2);
            }
        }
    }
    ui.painter().with_clip_rect(ui.clip_rect().intersect(r)).add(Shape::mesh(m));
}

/// The body of every card: round corners and one that is cut, like the pieces of the icons.
pub fn plate(r: Rect, fill: Color32, line: Color32) -> Shape {
    let round = 10.0f32.min(r.height() / 3.0);
    let cut = (r.height() * 0.2).clamp(6.0, 16.0);
    let arc = |c: Pos2, q: f32| (0..=5).map(move |i| c + round * Vec2::angled((q + i as f32 / 5.0) * std::f32::consts::FRAC_PI_2));
    let mut points: Vec<Pos2> = arc(r.left_top() + Vec2::splat(round), 2.0).collect();
    points.extend([r.right_top() - vec2(cut, 0.0), r.right_top() + vec2(0.0, cut)]);
    points.extend(arc(r.right_bottom() - Vec2::splat(round), 0.0).chain(arc(r.left_bottom() + vec2(round, -round), 1.0)));
    Shape::Path(egui::epaint::PathShape { points, closed: true, fill, stroke: egui::epaint::PathStroke::new(1.0, line).inside() })
}

/// The lit edge of an eclipse: `wide` at the angle `at`, nothing at the opposite side. Its edges fade over a pixel.
pub fn crescent(p: &egui::Painter, c: Pos2, r: f32, wide: f32, at: f32, color: Color32) {
    const N: u32 = 56;
    let mut m = Mesh::default();
    for i in 0..=N {
        let a = std::f32::consts::TAU * i as f32 / N as f32;
        let (w, u) = (wide * (0.5 + 0.5 * (a - at).cos()).powf(1.3), Vec2::angled(a));
        let (thin, none) = (color.gamma_multiply(w.min(1.0)), Color32::TRANSPARENT);
        let w = w.max(1.0);
        for (d, c2) in [(r + 0.5, none), (r - 0.5, thin), (r - w + 0.5, thin), (r - w - 0.5, none)] {
            m.colored_vertex(c + d * u, c2);
        }
        if i > 0 {
            for j in i * 4..i * 4 + 3 {
                m.add_triangle(j - 4, j - 3, j);
                m.add_triangle(j - 3, j, j + 1);
            }
        }
    }
    p.add(Shape::mesh(m));
}

/// An icon on the dark side of an eclipse. Under attention the light goes round and the iris wakes up.
pub fn glyph(ui: &mut Ui, icon: &'static str, tint: Color32, size: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    glyph_at(ui, icon, tint, r, 0.0);
    resp
}
pub fn glyph_at(ui: &Ui, icon: &'static str, tint: Color32, r: Rect, hot: f32) {
    let (p, c, out, hot) = (ui.painter(), r.center(), r.height() / 2.0 - 0.5, hot.clamp(0.0, 1.0));
    let at = (-52.0 + 64.0 * hot).to_radians();
    p.circle_filled(c, out, P.bg.lerp_to_gamma(tint, 0.05 + 0.07 * hot));
    crescent(p, c, out, (out * 0.17).max(2.2), at, tint.gamma_multiply(0.62 + 0.38 * hot));
    let bead = c - (out - out * 0.07) * Vec2::angled(at);
    let woke = icon_lit(ui, icon, c, (r.height() * 0.52).round(), tint.lerp_to_gamma(P.strong, 0.25 * hot), hot);
    p.circle_filled(bead, (out * 0.11).max(1.6), if woke { tint } else { tint.lerp_to_gamma(P.iris, hot) });
}

/// The main actions of a long page, always in sight: call it last. They float over what scrolls under them and rest
/// at the end of the page when it is short.
pub fn dock(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    const TALL: f32 = 60.0;
    let see = ui.clip_rect();
    let room = ui.available_rect_before_wrap();
    let top = (room.top() + 8.0).min(see.bottom() - TALL - 16.0);
    let r = Rect::from_min_size(pos2(room.left(), top), vec2(room.width(), TALL));
    ui.add_space(TALL + 16.0);
    // what is under it does not get its clicks
    ui.interact(r, ui.scope_id().with((id, "dock")), Sense::CLICK | Sense::DRAG); // not a button: no hand, no stop of the Tab key
    if top < room.top() {
        let mut m = Mesh::default();
        let (dark, clear) = (P.panel, Color32::TRANSPARENT);
        for (y, c) in [(r.top() - 26.0, clear), (r.top() + 8.0, dark), (see.bottom(), dark)] {
            m.colored_vertex(pos2(r.left() - 2.0, y), c);
            m.colored_vertex(pos2(r.right() + 2.0, y), c);
        }
        for n in [0, 2] {
            m.add_triangle(n, n + 1, n + 2);
            m.add_triangle(n + 1, n + 2, n + 3);
        }
        ui.painter().add(Shape::mesh(m));
    }
    ui.painter().add(plate(r, P.raised.lerp_to_gamma(P.card, 0.5), P.line_strong));
    let inside = UiBuilder::new().id_salt((id, "dock")).max_rect(r.shrink2(vec2(14.0, 10.0))).layout(Layout::left_to_right(Align::Center));
    add(&mut ui.new_child(inside));
}

/// The icon again, much larger and barely there, at the right end of a surface.
fn echo(ui: &mut Ui, icon: &'static str, r: Rect, size: f32, color: Color32, hot: f32) {
    let mut inside = ui.new_child(UiBuilder::new().id_salt("echo").max_rect(r));
    inside.shrink_clip_rect(r);
    icon_lit(&inside, icon, pos2(r.right() - size * 0.40, r.center().y + size * 0.06), size, color, 0.32 * hot);
}

/// The engraving of an iris: needles from `r0` to `r1` around `c`. `light` says how strong it is at a point.
pub fn engraving(p: &egui::Painter, c: Pos2, r0: f32, r1: f32, needles: u32, color: Color32, light: impl Fn(Pos2) -> f32) {
    engraving_to(p, c, r0, r1, needles, color, light, |_| 1.0);
}
/// The same, each needle with its own share of its length, by its number.
#[allow(clippy::too_many_arguments)]
pub fn engraving_to(p: &egui::Painter, c: Pos2, r0: f32, r1: f32, needles: u32, color: Color32, light: impl Fn(Pos2) -> f32, reach: impl Fn(u32) -> f32) {
    // the same drawing every time: noise from the number of the needle
    let noise = |n: u32, k: u32| ((n.wrapping_mul(0x9E37_79B1) ^ k.wrapping_mul(0x85EB_CA77)).wrapping_mul(0xC2B2_AE3D) >> 16 & 0xFFF) as f32 / 4095.0;
    let mut m = Mesh::default();
    for i in 0..needles {
        let a = std::f32::consts::TAU * (i as f32 + 0.7 * noise(i, 1)) / needles as f32;
        let from = r0 * (1.0 + 0.10 * noise(i, 2));
        let to = from + (r1 * (0.66 + 0.34 * noise(i, 3)) - from) * reach(i);
        let belly = from + (to - from) * (0.35 + 0.3 * noise(i, 4));
        let half = std::f32::consts::PI * belly / needles as f32 * (0.62 + 0.75 * noise(i, 5));
        let bend = 0.05 * (noise(i, 6) - 0.5);
        let (u, v) = (Vec2::angled(a), Vec2::angled(a + bend));
        let mid = c + belly * Vec2::angled(a + bend * 0.3);
        let side = half * u.rot90();
        let n = m.vertices.len() as u32;
        for (at, power) in [(c + from * u, 0.0), (mid + side, 0.0), (mid - side, 0.0), (c + to * v, 0.0), (mid, 1.0)] {
            m.colored_vertex(at, color.gamma_multiply(power * light(at).clamp(0.0, 1.0)));
        }
        for (x, y) in [(0, 1), (0, 2), (3, 1), (3, 2)] {
            m.add_triangle(n + x, n + y, n + 4);
        }
    }
    p.add(Shape::mesh(m));
}

/// A width that is only known after drawing: the one of the last pass, and another pass when it was wrong.
fn measured(ui: &mut Ui, id: Id, now: f32) {
    if ui.data(|d| d.get_temp::<f32>(id)).is_none_or(|w| (w - now).abs() > 0.5) {
        ui.data_mut(|d| d.insert_temp(id, now));
        ui.ctx().request_discard("a width was measured");
    }
}

/// Header of a tool: the name and the line of the menu, and its actions at the right. The first one added is at the far right.
pub fn head(ui: &mut Ui, t: &I18n, actions: impl FnOnce(&mut Ui)) {
    let id = here(ui.ctx()).id;
    page(ui, nav::name(t, id), nav::about(t, id), actions);
}

/// The same with other words.
pub fn page(ui: &mut Ui, title: &str, sub: &str, actions: impl FnOnce(&mut Ui)) {
    const TALL: f32 = 52.0;
    let h = here(ui.ctx());
    let id = ui.next_auto_id().with("actions");
    let need = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let beside = ui.available_width() - TALL - need > 320.0;
    let mut actions = Some(actions);
    ui.horizontal_top(|ui| {
        glyph(ui, h.icon, h.tint, TALL);
        ui.add_space(6.0);
        let wide = ui.available_width() - if beside { need + 16.0 } else { 0.0 };
        ui.allocate_ui(vec2(wide, TALL), |ui| {
            ui.vertical(|ui| {
                ui.set_width(wide);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).font(theme::display(23.0)).color(P.strong));
                    let what = words(ui.ctx()).tx("O que esta página faz", "What this page does");
                    if crate::guide::find(h.id).is_some() && crate::ui::icon_button(ui, "HelpCircle", what).clicked() {
                        nav::call("guide", h.id);
                    }
                });
                if !sub.is_empty() {
                    ui.add(egui::Label::new(RichText::new(sub).size(12.5).color(P.muted)).wrap());
                }
            });
        });
        if beside && let Some(add) = actions.take() {
            // the whole line is theirs: a search field in only the place of the last pass grew to its width over many frames
            let line = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), TALL));
            let mut ui = ui.new_child(UiBuilder::new().id_salt("actions").max_rect(line).layout(Layout::right_to_left(Align::Center)));
            add(&mut ui);
            let used = ui.min_rect().width();
            measured(&mut ui, id, used);
        }
    });
    if let Some(add) = actions {
        ui.add_space(2.0);
        ui.horizontal_wrapped(add);
    }
    ui.add_space(10.0);
}

/// Header of a view inside a page: `page` with the way back before it. True: back.
pub fn inner(ui: &mut Ui, back: &str, title: &str, sub: &str, actions: impl FnOnce(&mut Ui)) -> bool {
    ui.horizontal_top(|ui| {
        let r = ui.allocate_ui_with_layout(vec2(30.0, 52.0), Layout::left_to_right(Align::Center), |ui| crate::ui::icon_button(ui, "ArrowLeft", back).clicked()).inner;
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            page(ui, title, sub, actions);
        });
        r
    }).inner | back_keys(ui)
}

/// Escape and the side button of the mouse mean "back" inside a page, when nothing else waits for them. The window, which goes
/// back to the page before with the same button, leaves this press alone.
pub fn back_keys(ui: &Ui) -> bool {
    let ctx = ui.ctx();
    let typing = ctx.egui_wants_keyboard_input() || ctx.data(|d| d.get_temp::<Typing>(Id::NULL)).is_some_and(|t| t.0);
    let yes = !egui::Popup::is_any_open(ctx) && ctx.memory(|m| m.top_modal_layer().is_none())
        && ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra1) || !typing && i.key_pressed(egui::Key::Escape) && !i.modifiers.any());
    if yes {
        back_taken(ctx);
    }
    yes
}
/// A page used the button of the mouse that goes back or forward.
pub fn back_taken(ctx: &egui::Context) {
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(Id::NULL, BackAt(now)));
}
#[derive(Clone)]
struct BackAt(u64);
/// Something had the keyboard at the end of the last frame: egui takes it away with Escape before any page sees the key.
#[derive(Clone)]
struct Typing(bool);
/// What the person asked of the window: the page before (`Some(true)`) or the one after, unless the page took it for itself.
/// At the end of every frame.
pub fn step_keys(ctx: &egui::Context) -> Option<bool> {
    let typing = ctx.egui_wants_keyboard_input();
    ctx.data_mut(|d| d.insert_temp(Id::NULL, Typing(typing)));
    let free = !egui::Popup::is_any_open(ctx) && ctx.memory(|m| m.top_modal_layer().is_none());
    if !free || ctx.data(|d| d.get_temp::<BackAt>(Id::NULL)).is_some_and(|b| b.0 == ctx.cumulative_pass_nr()) {
        return None;
    }
    ctx.input_mut(|i| {
        let mut hit = |b, k| i.pointer.button_pressed(b) || !typing && i.consume_key(egui::Modifiers::ALT, k);
        if hit(egui::PointerButton::Extra1, egui::Key::ArrowLeft) { Some(true) } else { hit(egui::PointerButton::Extra2, egui::Key::ArrowRight).then_some(false) }
    })
}

/// Reads the page again: the same button in the same place on every page, and F5. While it reads, the spinner is there.
pub fn again(ui: &mut Ui, t: &I18n, busy: bool) -> bool {
    if busy {
        ui.allocate_ui_with_layout(vec2(30.0, 28.0), Layout::centered_and_justified(egui::Direction::LeftToRight), crate::ui::spinner);
        return false;
    }
    let clicked = crate::ui::icon_button(ui, "RefreshCw", t.tx("Atualizar", "Refresh")).on_hover_text("F5").clicked();
    // behind a question, or turned off, the key does nothing either
    let free = ui.is_enabled() && ui.ctx().memory(|m| m.top_modal_layer().is_none_or(|l| l == ui.layer_id()));
    clicked || free && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5))
}

/// Something to open or to choose: the whole card is the button, and it lights up under the mouse.
pub fn tile(ui: &mut Ui, icon: &'static str, tint: Color32, title: &str, line: &str, badge: Option<(&str, Color32)>) -> Response {
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::click());
        let (enabled, mark) = (ui.is_enabled(), badge.map_or("", |b| b.0));
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("{title}. {line} {mark}")));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let hot = surface(ui, r, &resp, tint, false);
        echo(ui, icon, r.shrink(1.0), 112.0, tint.gamma_multiply(0.055 + 0.05 * hot), hot);
        let g = Rect::from_center_size(pos2(r.left() + 40.0, r.center().y), Vec2::splat(48.0));
        glyph_at(ui, icon, tint, g, hot);
        let left = g.right() + 14.0;
        let mut right = r.right() - 14.0;
        if let Some((s, c)) = badge {
            let b = text_in(ui, s, theme::medium(10.5), c, 120.0, 1);
            let at = Rect::from_min_size(pos2(right - b.size().x - 12.0, r.top() + 13.0), b.size() + vec2(12.0, 5.0));
            ui.painter().rect_filled(at, 6.0, c.gamma_multiply(0.13));
            ui.painter().galley(at.min + vec2(6.0, 2.5), b, c);
            right = at.left() - 8.0;
        }
        let name = text_in(ui, title, theme::semibold(14.5), P.strong, right - left, 1);
        let quiet = quiet(hot);
        let about = text_in(ui, line, FontId::proportional(12.0), quiet, r.right() - 14.0 - left, 2);
        let top = r.center().y - (name.size().y + 3.0 + about.size().y) / 2.0;
        let y = top + name.size().y + 3.0;
        ui.painter().galley(pos2(left, top), name, P.strong);
        ui.painter().galley(pos2(left, y), about, quiet);
        resp
    })
}
/// The second line of a card: it gets clearer as the card does, or it would be harder to read under the mouse.
pub fn quiet(hot: f32) -> Color32 {
    P.muted.lerp_to_gamma(P.text, 0.6 * hot)
}

/// The card of something that is clicked: fill, edge and the light that follows the mouse. Gives how lit it is, 0..1.
pub fn surface(ui: &Ui, r: Rect, resp: &Response, tint: Color32, on: bool) -> f32 {
    let ctx = ui.ctx();
    // over a button of its own the card stays lit
    let over = resp.hovered() || resp.contains_pointer() && resp.enabled() && !ui.input(|i| i.pointer.any_down());
    let hot = motion::on(ctx, resp.id.with("hot"), over || resp.has_focus(), motion::BASE);
    let down = motion::on(ctx, resp.id.with("down"), resp.is_pointer_button_down_on(), motion::FAST);
    let edge = if resp.has_focus() { P.corona } else if on { tint.gamma_multiply(0.8) } else { P.line.lerp_to_gamma(P.line_strong, hot) };
    let rest = if on { P.raised } else { P.card };
    ui.painter().add(plate(r, rest.lerp_to_gamma(P.raised, hot * (1.0 - 0.6 * down)), edge));
    if hot > 0.0 && let Some(at) = ui.input(|i| i.pointer.hover_pos()).filter(|p| r.contains(*p)) {
        glow(ui, r.shrink(1.0), at, 200.0, tint, 0.13 * hot);
    }
    hot
}

/// One reading: what it is, how much and, with a whole to compare to, a bar.
#[derive(Clone, Copy)]
pub struct Metric<'a> {
    pub icon: &'static str,
    pub tint: Color32,
    pub label: &'a str,
    pub value: &'a str,
    pub detail: &'a str,
    /// 0..1
    pub level: Option<f32>,
    /// A high level is a problem (space, memory, heat) and not just work being done: amber from 85%, red from 95%.
    pub alarm: bool,
    /// It opens something.
    pub link: bool,
}

fn level_tint(level: Option<f32>, alarm: bool, tint: Color32) -> Color32 {
    match level {
        Some(l) if alarm && l >= 0.95 => P.bad,
        Some(l) if alarm && l >= 0.85 => P.warn,
        _ => tint,
    }
}
pub fn metric(ui: &mut Ui, m: Metric) -> Response {
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 88.0), if m.link { Sense::click() } else { Sense::hover() });
        resp.widget_info(|| WidgetInfo::labeled(if m.link { Role::Button } else { Role::Label }, true, format!("{}: {}. {}", m.label, m.value, m.detail)));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let quiet = if m.link {
            quiet(surface(ui, r, &resp, m.tint, false))
        } else {
            ui.painter().add(plate(r, P.card, P.line));
            P.muted
        };
        let (x, w) = (r.left() + 14.0, r.width() - 28.0);
        icon_at(ui, m.icon, pos2(x + 7.0, r.top() + 20.0), 14.0, m.tint);
        let color = level_tint(m.level, m.alarm, m.tint);
        // the letters of numbers are for numbers: a word ("Desligado", "GTX 1660", "2 h 5 min") goes in the ones of the titles
        let word = m.value.matches(' ').count() > 1 || m.value.chars().take_while(|c| c.is_alphabetic()).count() > 2 || !m.value.contains(|c: char| c.is_ascii_digit()) && m.value.contains(char::is_alphabetic);
        let texts = [
            (text_in(ui, m.label, FontId::proportional(12.0), quiet, w - 22.0, 1), pos2(x + 22.0, r.top() + 12.0)),
            (text_in(ui, m.value, if word { theme::display(18.0) } else { theme::mono(19.0) }, P.strong, w, 1), pos2(x, r.top() + 32.0)),
            (text_in(ui, m.detail, FontId::proportional(11.5), quiet, w, 1), pos2(x, r.top() + 60.0)),
        ];
        for (g, at) in texts {
            ui.painter().galley(at, g, P.text);
        }
        if let Some(l) = m.level {
            let track = Rect::from_min_max(pos2(x, r.bottom() - 9.0), pos2(x + w, r.bottom() - 6.0));
            ui.painter().rect_filled(track, 2.0, P.line);
            let v = calm(ui, resp.id.with("level"), l.clamp(0.0, 1.0));
            ui.painter().rect_filled(track.with_max_x(track.left() + track.width() * v), 2.0, color);
        }
        resp
    })
}

/// Glides to `goal`, but a reading that only wobbles goes there at once: it must not keep the graphics card drawing.
pub fn calm(ui: &Ui, id: Id, goal: f32) -> f32 {
    let last = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let shown = motion::to(ui.ctx(), id.with("to"), goal, if (goal - last).abs() > 0.02 { motion::SLOW } else { 0.0 });
    ui.data_mut(|d| d.insert_temp(id, shown));
    shown
}

/// One part of the PC on a card that opens its page: the dial at the left, what it is and how it is at the right.
#[derive(Clone, Copy)]
pub struct Dial<'a> {
    pub icon: &'static str,
    pub tint: Color32,
    pub name: &'a str,
    /// 0..1; without it the icon takes the place of the dial.
    pub value: Option<f32>,
    /// See `Metric::alarm`.
    pub alarm: bool,
    pub text: &'a str,
    pub line: &'a str,
    pub detail: &'a str,
}
pub fn dial(ui: &mut Ui, d: &Dial) -> Response {
    dial_tall(ui, d, 0.0, |_, _, _| {})
}
/// The same card with `extra` points free below, where `more` draws: a chart, bars. It gets that place and the card.
pub fn dial_tall(ui: &mut Ui, d: &Dial, extra: f32, more: impl FnOnce(&Ui, Rect, &Response)) -> Response {
    motion::staged(ui, |ui| {
        let (all, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0 + extra), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}: {} {} {}", d.name, d.text, d.line, d.detail)));
        if !ui.is_rect_visible(all) {
            return resp;
        }
        let hot = surface(ui, all, &resp, d.tint, false);
        let r = all.with_max_y(all.top() + 92.0);
        if extra > 0.0 {
            more(ui, Rect::from_min_max(pos2(all.left() + 14.0, r.bottom()), all.max - vec2(14.0, 10.0)), &resp);
        }
        let g = Rect::from_center_size(pos2(r.left() + 46.0, r.center().y), Vec2::splat(64.0));
        if d.value.is_some() {
            ring_at(ui, g, resp.id, d.value, level_tint(d.value, d.alarm, d.tint), d.text);
        } else {
            glyph_at(ui, d.icon, d.tint, g.shrink(9.0), hot);
        }
        let (x, w) = (g.right() + 14.0, r.right() - g.right() - 24.0);
        let line = |size: f32| text_in(ui, d.line, theme::medium(size), P.strong, w, 1);
        let mut texts = vec![text_in(ui, d.name, theme::medium(11.5), d.tint, w, 1), [13.0, 12.0].map(line).into_iter().find(|g| !g.elided).unwrap_or_else(|| line(11.0))];
        if !d.detail.is_empty() {
            texts.push(text_in(ui, d.detail, theme::mono(11.5), quiet(hot), w, 1));
        }
        let cut = texts.iter().any(|g| g.elided);
        let tall: f32 = texts.iter().map(|g| g.size().y + 3.0).sum::<f32>() - 3.0;
        let mut y = r.center().y - tall / 2.0;
        for g in texts {
            let h = g.size().y;
            ui.painter().galley(pos2(x, y), g, P.text);
            y += h + 3.0;
        }
        if cut { resp.on_hover_text(format!("{}\n{}", d.line, d.detail).trim().to_string()) } else { resp }
    })
}

/// A dial with the bead of the brand at the end of the arc. `value` 0..1; `text` goes in the middle.
pub fn ring(ui: &mut Ui, size: f32, value: Option<f32>, tint: Color32, name: &str, text: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, if text.is_empty() { name.into() } else { format!("{name}: {text}") }));
    if ui.is_rect_visible(rect) {
        ring_at(ui, rect, resp.id, value, tint, text);
    }
    resp
}
fn ring_at(ui: &Ui, rect: Rect, id: Id, value: Option<f32>, tint: Color32, text: &str) {
    let size = rect.height();
    let (c, wide) = (rect.center(), (size * 0.07).max(3.0));
    let radius = size / 2.0 - wide;
    let p = ui.painter();
    p.circle_stroke(c, radius, Stroke::new(wide, P.line));
    if let Some(v) = value {
        let end = std::f32::consts::TAU * calm(ui, id.with("ring"), v.clamp(0.0, 1.0));
        let at = |a: f32| c + radius * vec2(a.sin(), -a.cos());
        let n = (end * 14.0).ceil().max(1.0);
        if end > 0.01 {
            p.add(Shape::line((0..=n as usize).map(|i| at(end * i as f32 / n)).collect(), Stroke::new(wide, tint)));
            p.circle_filled(at(0.0), wide / 2.0, tint);
        }
        p.circle_filled(at(end), wide * 1.15, P.card);
        p.circle_filled(at(end), wide * 0.8, tint);
    }
    p.text(c, Align2::CENTER_CENTER, text, theme::display((size * 0.23).max(11.0)), P.strong);
}

/// A word about the state of something. As tall as the word, however tall the line is that it stands on.
pub fn badge(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let g = text_in(ui, text, theme::medium(10.5), color, f32::INFINITY, 1);
    // its own size, however tall the line it is on
    let (r, resp) = ui.allocate_exact_size(g.size() + vec2(12.0, 4.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().rect_filled(r, 6.0, color.gamma_multiply(0.13));
    ui.painter().galley(r.min + vec2(6.0, 2.0), g, color);
    resp
}

/// Nothing to show: what this is, and the way out.
pub fn empty(ui: &mut Ui, icon: &'static str, title: &str, text: &str, actions: impl FnOnce(&mut Ui)) {
    let tint = here(ui.ctx()).tint;
    ui.vertical_centered(|ui| {
        ui.add_space(26.0);
        glyph(ui, icon, tint, 58.0);
        ui.add_space(6.0);
        ui.label(RichText::new(title).font(theme::display(16.5)).color(P.strong));
        if !text.is_empty() {
            ui.scope(|ui| {
                ui.set_max_width(ui.available_width().min(520.0));
                ui.add(egui::Label::new(RichText::new(text).color(P.muted)).wrap());
            });
        }
        ui.add_space(6.0);
        middle(ui, actions);
        ui.add_space(26.0);
    });
}
/// A row in the middle of the space.
pub fn middle(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let id = ui.next_auto_id().with("middle");
    let need = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let all = ui.available_width();
    ui.allocate_ui_with_layout(vec2(all, 30.0), Layout::left_to_right(Align::Center), |ui| {
        ui.add_space(((all - need) / 2.0).max(0.0));
        let from = ui.cursor().left();
        add(ui);
        let used = (ui.min_rect().right() - from).max(0.0);
        measured(ui, id, used);
    });
}

/// The shape of what is still loading.
pub fn skeleton(ui: &mut Ui, size: Vec2) -> Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| WidgetInfo::new(Role::ProgressIndicator));
    if ui.is_rect_visible(r) {
        // a slow breath, twenty times a second: no need for the whole speed of the screen
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        let t = ui.input(|i| i.time) as f32;
        let v = 0.5 + 0.5 * (t * 3.0 - (r.left() + r.top()) / 260.0).sin();
        ui.painter().rect_filled(r, (r.height() / 4.0).min(14.0), P.card.lerp_to_gamma(P.raised, 0.35 + 0.65 * v));
    }
    resp
}

/// Equal cells, as many per line as fit in `min` points each. A `card` that ends its cell goes down as far as the tallest one of
/// its line: only what is painted grows, so nothing is measured twice and nothing jumps when the content shrinks.
pub fn grid(ui: &mut Ui, min: f32, count: usize, mut cell: impl FnMut(&mut Ui, usize)) {
    const GAP: f32 = 10.0;
    let all = ui.available_width();
    let cols = (((all + GAP) / (min + GAP)) as usize).clamp(1, count.max(1));
    let wide = (all - GAP * (cols - 1) as f32) / cols as f32;
    for first in (0..count).step_by(cols) {
        let at = ui.cursor().min;
        let mut tall = 0.0f32;
        let mut feet = vec![];
        let last = Id::unique("dh-last-card");
        for n in first..(first + cols).min(count) {
            let r = Rect::from_min_size(at + vec2((wide + GAP) * (n - first) as f32, 0.0), vec2(wide, f32::INFINITY));
            let mut c = ui.new_child(UiBuilder::new().id_salt(n).max_rect(r).layout(Layout::top_down(Align::Min)));
            cell(&mut c, n);
            tall = tall.max(c.min_rect().height());
            feet.extend(ui.data_mut(|d| d.remove_temp::<Option<(ShapeIdx, Rect)>>(last)).flatten().filter(|f| (f.1.bottom() - c.min_rect().bottom()).abs() < 1.0));
        }
        for (shape, r) in feet {
            let more = at.y + tall - r.bottom();
            if more > 0.5 {
                // it may be on its way in: its own points move, wherever they are now
                ui.ctx().graphics_mut(|g| g.entry(ui.layer_id()).mutate_shape(shape, |s| if let Shape::Path(p) = &mut s.shape {
                    let mid = p.visual_bounding_rect().center().y;
                    p.points.iter_mut().filter(|q| q.y > mid).for_each(|q| q.y += more);
                }));
            }
        }
        ui.allocate_rect(Rect::from_min_size(at, vec2(all, tall)), Sense::hover());
        ui.add_space(GAP - ui.spacing().item_spacing.y);
    }
}

/// The `min` of a `grid` whose cells are always the same few, so that they fill its lines: 3 and 3, and not 5 and 1.
pub fn even(wide: f32, min: f32, count: usize) -> f32 {
    let all = wide + 10.0;
    let fit = ((all / (min + 10.0)) as usize).max(1);
    if count > fit { all / count.div_ceil(count.div_ceil(fit)) as f32 - 10.5 } else { min }
}

/// Cells of different sizes on lines of `cols` columns: how many columns each one takes and how tall it is. Narrow windows get
/// fewer columns, and a cell never takes more than there are.
pub fn spans(ui: &mut Ui, min: f32, cols: usize, cells: &[(usize, f32)], mut cell: impl FnMut(&mut Ui, usize)) {
    const GAP: f32 = 10.0;
    let all = ui.available_width();
    let mut cols = cols.max(1);
    while cols > 1 && (all + GAP) / (min + GAP) < cols as f32 {
        cols = cols.div_ceil(2); // 4, 2, 1: the lines stay full
    }
    let wide = (all - GAP * (cols - 1) as f32) / cols as f32;
    let mut n = 0;
    while n < cells.len() {
        let (at, first) = (ui.cursor().min, n);
        let (mut used, mut tall) = (0, 0.0f32);
        while let Some((span, h)) = cells.get(n).map(|c| (c.0.clamp(1, cols), c.1)).filter(|c| used + c.0 <= cols) {
            let r = Rect::from_min_size(at + vec2((wide + GAP) * used as f32, 0.0), vec2(wide * span as f32 + GAP * (span - 1) as f32, h));
            let mut c = ui.new_child(UiBuilder::new().id_salt(n).max_rect(r).layout(Layout::top_down(Align::Min)));
            cell(&mut c, n);
            (used, tall, n) = (used + span, tall.max(h), n + 1);
        }
        debug_assert!(n > first);
        ui.allocate_rect(Rect::from_min_size(at, vec2(all, tall)), Sense::hover());
        ui.add_space(GAP - ui.spacing().item_spacing.y);
    }
}

/// One line of a list, `tall` points high: it lights up under the mouse and all of it can be clicked; buttons inside still work by
/// themselves. `name` is for the screen reader. Out of sight it costs nothing, so a list may have thousands.
/// Inside, `at_right` first for badges and buttons, then the rest with `lines`.
pub fn row(ui: &mut Ui, id: impl egui::AsIdSalt, name: &str, on: bool, tall: f32, add: impl FnOnce(&mut Ui)) -> Response {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), tall));
    let id = ui.scope_id().with(id);
    let resp = ui.interact(r, id, Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, name));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let hot = motion::on(ui.ctx(), id.with("hot"), resp.contains_pointer() || resp.has_focus(), motion::FAST);
    let edge = if resp.has_focus() { P.corona } else if on { P.line_strong.lerp_to_gamma(P.faint, hot) } else { P.line.gamma_multiply(hot) };
    let fill = if on { P.card.lerp_to_gamma(P.raised, 0.6 + 0.4 * hot) } else { P.raised.gamma_multiply(hot * 0.8) };
    ui.painter().rect(r, 10.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    let mut inside = ui.new_child(UiBuilder::new().id_salt(id.with("in")).max_rect(r.shrink2(vec2(12.0, 2.0))).layout(Layout::left_to_right(Align::Center)));
    add(&mut inside);
    resp
}

/// What goes at the right end of a line, the first one added at the far right. What is added to the line after this uses the space left.
pub fn at_right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = ui.available_rect_before_wrap();
    let mut c = ui.new_child(UiBuilder::new().id_salt("right").max_rect(r).layout(Layout::right_to_left(Align::Center)));
    let v = add(&mut c);
    ui.set_max_width((c.min_rect().left() - r.left() - 10.0).max(0.0));
    v
}

/// A name and a quieter line under it, both cut to the width that is left. `line` may be empty.
pub fn lines(ui: &mut Ui, name: &str, line: &str) -> Response {
    let wide = ui.available_width();
    let a = text_in(ui, name, theme::medium(13.0), P.text, wide, 1);
    let b = (!line.is_empty()).then(|| text_in(ui, line, FontId::proportional(12.0), P.muted, wide, 1));
    let (h, second) = (a.size().y, b.as_ref().map_or(0.0, |b| b.size().y + 2.0));
    let (r, resp) = ui.allocate_exact_size(vec2(wide, h + second), Sense::hover());
    let cut = a.elided || b.as_ref().is_some_and(|b| b.elided);
    ui.painter().galley(r.min, a, P.text);
    if let Some(b) = b {
        ui.painter().galley(r.min + vec2(0.0, h + 2.0), b, P.muted);
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}. {line}")));
    if cut { resp.on_hover_text(if line.is_empty() { name.to_string() } else { format!("{name}\n{line}") }) } else { resp }
}

/// The parts of a page with their icons: a list at the left that stays in sight or, when the window is narrow, one line above it:
/// tabs, or icons over short names when they are too many. An item without an icon is the line between two groups.
pub fn side<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, items: &[(T, &'static str, &str)], content: impl FnOnce(&mut Ui, T)) {
    const WIDE: f32 = 178.0;
    if ui.available_width() < 1100.0 {
        if items.len() > 8 { strip(ui, current, items) } else { tabs_with(ui, current, items) }
        return content(ui, *current);
    }
    let (ctx, id, tint) = (ui.ctx().clone(), ui.next_auto_id().with("side"), here(ui.ctx()).tint);
    let old = *current;
    ui.horizontal_top(|ui| {
        let top = ui.cursor().min;
        let stay = (ui.clip_rect().top() + 16.0 - top.y).max(0.0);
        let tall = items.iter().map(|i| if i.1.is_empty() { 13.0 } else { 36.0 }).sum();
        let area = Rect::from_min_size(top + vec2(0.0, stay), vec2(WIDE, tall));
        let mut list = ui.new_child(UiBuilder::new().id_salt("side").max_rect(area).layout(Layout::top_down(Align::Min)));
        list.spacing_mut().item_spacing.y = 2.0;
        let light = list.painter().add(Shape::Noop);
        for (tab, icon, label) in items {
            if icon.is_empty() {
                let r = list.allocate_space(vec2(WIDE, 11.0)).1;
                list.painter().hline(r.x_range().shrink(12.0), r.center().y, Stroke::new(1.0, P.line));
                continue;
            }
            let (r, resp) = list.allocate_exact_size(vec2(WIDE, 34.0), Sense::click());
            let on = old == *tab;
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, *label));
            ctx.accesskit_node_builder(resp.id, |n| n.set_selected(on));
            if on {
                let y = motion::to(&ctx, id.with("light"), r.top() - area.top(), motion::BASE);
                let at = Rect::from_min_size(area.min + vec2(0.0, y), r.size());
                list.painter().set(light, Shape::Vec(vec![Shape::rect_filled(at, 9.0, P.raised), Shape::rect_filled(Rect::from_min_size(at.min + vec2(0.0, 9.0), vec2(3.0, 16.0)), 1.5, tint)]));
            }
            let hot = motion::on(&ctx, resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
            if !on && hot > 0.0 {
                list.painter().rect_filled(r, 9.0, P.raised.gamma_multiply(0.8 * hot));
            }
            if resp.has_focus() {
                list.painter().rect_stroke(r, 9.0, Stroke::new(1.0, P.corona), StrokeKind::Inside);
            }
            let c = if on { P.strong } else { P.soft.lerp_to_gamma(P.strong, hot) };
            icon_lit(&list, icon, pos2(r.left() + 20.0, r.center().y), 17.0, if on { tint } else { c }, if on { 1.0 } else { hot });
            let g = text_in(&list, label, if on { theme::medium(12.5) } else { FontId::proportional(12.5) }, c, WIDE - 46.0, 1);
            list.painter().galley(pos2(r.left() + 38.0, r.center().y - g.size().y / 2.0), g, c);
            if resp.clicked() {
                *current = *tab;
            }
        }
        ui.allocate_space(vec2(WIDE, tall));
        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            let n = items.iter().position(|i| i.0 == old).unwrap_or(0);
            ui.multiply_opacity(motion::changed(&ctx, id, n));
            content(ui, old);
        });
    });
}

/// Every part on one line, its icon over its name, as in the rail. The room that the names leave is shared among them.
fn strip<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, items: &[(T, &'static str, &str)]) {
    const BREAK: f32 = 13.0;
    let (ctx, id, tint, old) = (ui.ctx().clone(), ui.next_auto_id().with("strip"), here(ui.ctx()).tint, *current);
    let (track, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
    ui.painter().rect(track, 11.0, P.bg.gamma_multiply(0.7), Stroke::new(1.0, P.line), StrokeKind::Inside);
    let light = ui.painter().add(Shape::Noop);
    let all = track.shrink(3.0);
    let name = |ui: &Ui, s: &str, c: Color32, wide: f32| text_in(ui, s, theme::medium(10.5), c, wide, 1);
    let wide: Vec<f32> = items.iter().map(|i| if i.1.is_empty() { BREAK } else { name(ui, i.2, P.muted, 200.0).size().x }).collect();
    let air = (all.width() - wide.iter().sum::<f32>()) / items.iter().filter(|i| !i.1.is_empty()).count().max(1) as f32;
    let mut x = all.left();
    for (n, ((tab, icon, label), wide)) in items.iter().zip(wide).enumerate() {
        if icon.is_empty() {
            ui.painter().vline(x + BREAK / 2.0, all.y_range().shrink(13.0), Stroke::new(1.0, P.line));
            x += BREAK;
            continue;
        }
        let r = Rect::from_min_size(pos2(x, all.top()), vec2(wide + air, all.height()));
        x = r.right();
        let resp = ui.interact(r, id.with(n), Sense::click());
        let on = old == *tab;
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, *label));
        ctx.accesskit_node_builder(resp.id, |n| n.set_selected(on));
        let hot = motion::on(&ctx, resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
        if on {
            // the light slides to the chosen one
            let go = |k: &str, v: f32| motion::to(&ctx, id.with(k), v, motion::BASE);
            let at = Rect::from_min_size(pos2(all.left() + go("x", r.left() - all.left()), r.top()), vec2(go("w", r.width()), r.height()));
            ui.painter().set(light, egui::epaint::RectShape::new(at, 8.0, P.raised, Stroke::new(1.0, P.line_strong), StrokeKind::Inside));
        } else if hot > 0.0 {
            ui.painter().rect_filled(r, 8.0, P.raised.gamma_multiply(0.8 * hot));
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(r, 8.0, Stroke::new(1.0, P.corona), StrokeKind::Inside);
        }
        let c = if on { P.strong } else { P.soft.lerp_to_gamma(P.strong, hot) };
        icon_lit(ui, icon, pos2(r.center().x, r.top() + 19.0), 19.0, if on { tint } else { c }, if on { 1.0 } else { hot });
        let g = name(ui, label, c, r.width() - 4.0);
        ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, r.bottom() - 7.0 - g.size().y), g, c);
        if resp.clicked() {
            *current = *tab;
        }
    }
    ui.add_space(4.0);
    let n = items.iter().position(|i| i.0 == old).unwrap_or(0);
    ui.multiply_opacity(motion::changed(&ctx, id, n));
}

/// The explanation that would make the page long: behind a question mark, on hover or click.
pub fn tip(ui: &mut Ui, text: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
    icon_at(ui, "HelpCircle", r.center(), 15.0, P.muted.lerp_to_gamma(P.strong, hot));
    let body = |ui: &mut Ui| {
        ui.set_max_width(320.0);
        ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.text)).wrap());
    };
    egui::Popup::from_toggle_button_response(&resp).width(320.0).show(body);
    resp.on_hover_ui(body)
}

/// A shortcut as the keys of a keyboard. `keys`: "Ctrl+Shift+F9".
pub fn keys(ui: &mut Ui, keys: &str) -> Response {
    let caps: Vec<_> = keys.split('+').map(str::trim).filter(|k| !k.is_empty()).map(|k| text_in(ui, k, theme::mono(11.0), P.text, 120.0, 1)).collect();
    let wide: f32 = caps.iter().map(|g| (g.size().x + 14.0).max(24.0) + 4.0).sum::<f32>() - 4.0;
    let (r, resp) = ui.allocate_exact_size(vec2(wide.max(0.0), 24.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, keys));
    let mut x = r.left();
    for g in caps {
        let cap = Rect::from_min_size(pos2(x, r.top()), vec2((g.size().x + 14.0).max(24.0), 24.0));
        ui.painter().rect_filled(cap, 6.0, P.line_strong);
        ui.painter().rect(cap.with_max_y(cap.bottom() - 2.0), 6.0, P.raised, Stroke::new(1.0, P.line_strong), StrokeKind::Inside);
        ui.painter().galley(cap.center() - g.size() / 2.0 - vec2(0.0, 1.0), g, P.text);
        x = cap.right() + 4.0;
    }
    resp
}

/// Where a file is dropped. It is also a button that opens the file picker, so the caller answers `clicked()` too.
pub fn drop_zone(ui: &mut Ui, icon: &'static str, title: &str, sub: &str) -> Response {
    let tint = here(ui.ctx()).tint;
    motion::staged(ui, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 148.0), Sense::click());
        let enabled = ui.is_enabled();
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("{title}. {sub}")));
        if !ui.is_rect_visible(r) {
            return resp;
        }
        let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::BASE);
        ui.painter().rect_filled(r, 14.0, P.card.lerp_to_gamma(P.raised, hot));
        glow(ui, r, r.center(), 260.0, tint, 0.05 + 0.07 * hot);
        let edge = r.shrink(7.0);
        let round: Vec<Pos2> = egui::epaint::PathShape::closed_line(rounded(edge, 10.0), Stroke::NONE).points;
        let dash = Stroke::new(1.2, P.line_strong.lerp_to_gamma(P.corona, hot));
        ui.painter().extend(Shape::dashed_line(&[round.clone(), vec![round[0]]].concat(), dash, 6.0, 5.0));
        glyph_at(ui, icon, tint, Rect::from_center_size(pos2(r.center().x, r.top() + 46.0), Vec2::splat(46.0)), hot);
        let mut y = r.top() + 80.0;
        for (s, f, c) in [(title, theme::semibold(13.5), P.strong), (sub, FontId::proportional(12.0), quiet(hot))] {
            let g = text_in(ui, s, f, c, r.width() - 40.0, 1);
            let h = g.size().y;
            ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, y), g, c);
            y += h + 4.0;
        }
        resp
    })
}
/// The outline of a rectangle with round corners.
fn rounded(r: Rect, radius: f32) -> Vec<Pos2> {
    let corners = [(r.right_top() + vec2(-radius, radius), -1.0), (r.right_bottom() + vec2(-radius, -radius), 0.0), (r.left_bottom() + vec2(radius, -radius), 1.0), (r.left_top() + vec2(radius, radius), 2.0)];
    corners.into_iter().flat_map(|(c, q)| (0..=6).map(move |i| c + radius * Vec2::angled((q + i as f32 / 6.0) * std::f32::consts::FRAC_PI_2))).collect()
}

/// A list that is still coming, in its own shape, or what went wrong. True: try again.
pub fn waiting(ui: &mut Ui, t: &I18n, error: Option<&str>, rows: usize, tall: f32) -> bool {
    if let Some(e) = error {
        notice(ui, P.bad, e);
        ui.add_space(4.0);
        return act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked();
    }
    for _ in 0..rows {
        skeleton(ui, vec2(ui.available_width(), tall));
    }
    false
}

/// The big button that starts the thing the page is about: a game, a test.
pub fn play(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    big(ui, "PlayFill", text, enabled)
}
/// The same one while it runs: it ends it.
pub fn stop(ui: &mut Ui, text: &str) -> Response {
    big(ui, "StopFill", text, true)
}
fn big(ui: &mut Ui, icon: &'static str, text: &str, enabled: bool) -> Response {
    let g = text_in(ui, text, theme::semibold(14.5), P.ink, 260.0, 1);
    let sense = if enabled && ui.is_enabled() { Sense::click() } else { Sense::hover() };
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 62.0, 42.0), sense);
    let enabled = enabled && ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
    let down = motion::on(ui.ctx(), resp.id.with("down"), resp.is_pointer_button_down_on(), motion::FAST);
    let body = r.shrink(1.2 * down);
    let (fill, ink) = if enabled { (P.corona.lerp_to_gamma(P.corona_hover, hot), P.ink) } else { (P.card, P.soft) };
    ui.painter().rect(body, 12.0, fill, Stroke::new(1.0, if enabled { fill } else { P.line_strong }), StrokeKind::Inside);
    icon_at(ui, icon, pos2(r.left() + 26.0, r.center().y), 17.0, ink);
    ui.painter().galley_with_override_text_color(pos2(r.left() + 42.0, r.center().y - g.size().y / 2.0), g, ink);
    if resp.has_focus() {
        ui.painter().rect_stroke(r.expand(2.0), 14.0, Stroke::new(1.5, P.corona), StrokeKind::Outside);
    }
    resp
}

/// On or off, for what takes effect at once.
pub fn switch(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    let words = ui.data_mut(|d| {
        d.insert_temp(Id::unique(WORDS).with("taken"), ui.is_enabled());
        d.remove_temp::<(bool, bool)>(Id::unique(WORDS)).unwrap_or_default()
    });
    if r.clicked() || words.0 && ui.is_enabled() {
        *on = !*on;
        r.mark_changed();
    }
    let (enabled, lit) = (ui.is_enabled(), *on);
    r.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, lit, name));
    if ui.is_rect_visible(rect) {
        let v = motion::to(ui.ctx(), r.id.with(name), f32::from(u8::from(lit)), motion::BASE);
        let hot = motion::on(ui.ctx(), r.id.with("hot"), r.hovered() || words.1, motion::FAST);
        let p = ui.painter();
        p.rect(rect, 10.0, P.bg.lerp_to_gamma(P.corona, v), Stroke::new(1.0, P.line_strong.lerp_to_gamma(P.soft, hot).lerp_to_gamma(P.corona, v)), StrokeKind::Inside);
        let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, v);
        p.circle_filled(pos2(x, rect.center().y), 5.5 + hot, P.soft.lerp_to_gamma(P.ink, v));
        if r.has_focus() {
            p.rect_stroke(rect.expand(2.0), 12.0, Stroke::new(1.5, P.corona), StrokeKind::Outside);
        }
    }
    r
}

/// What the mouse does over the words of a `setting`, clicked and over, for the switch beside them.
const WORDS: &str = "dh-setting-words";
/// A line of settings: what it is at the left, the control at the right. A click on the words moves its switch.
pub fn setting<R>(ui: &mut Ui, icon: &'static str, title: &str, help: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    let tint = here(ui.ctx()).tint;
    let id = ui.next_auto_id().with("control");
    let need = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(40.0);
    ui.horizontal(|ui| {
        glyph(ui, icon, tint, 32.0);
        ui.add_space(4.0);
        let wide = (ui.available_width() - need - 20.0).max(120.0);
        let words = ui.allocate_ui(vec2(wide, 32.0), |ui| {
            ui.vertical(|ui| {
                ui.set_width(wide);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add_space(if help.is_empty() { 7.0 } else { 0.0 });
                ui.label(RichText::new(title).font(theme::medium(13.0)).color(P.text));
                if !help.is_empty() {
                    ui.add(egui::Label::new(RichText::new(help).size(12.0).color(P.muted)).wrap());
                }
            });
        }).response.rect;
        // only when there was a switch to move; not another stop of the Tab key
        let mouse = ui.data(|d| d.get_temp(id.with("switch"))) == Some(true);
        let mouse = mouse.then(|| ui.interact(words, id.with("words"), Sense::CLICK)).map(|r| (r.clicked(), r.hovered()));
        ui.data_mut(|d| d.insert_temp(Id::unique(WORDS), mouse.unwrap_or_default()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let v = ui.name_inputs(title, control); // lists and numbers, for a screen reader
            let used = ui.min_rect().width();
            measured(ui, id, used);
            ui.data_mut(|d| {
                d.remove_temp::<(bool, bool)>(Id::unique(WORDS));
                let switch = d.remove_temp::<bool>(Id::unique(WORDS).with("taken")) == Some(true);
                d.insert_temp(id.with("switch"), switch);
            });
            v
        }).inner
    }).inner
}

/// A field to look for something, with the magnifier and a way to clear it.
pub fn search(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let full = !text.is_empty();
    let mut r = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width).margin(Margin { left: 32, right: 10 + 18 * i8::from(full), top: 7, bottom: 7 })
        .event_filter(egui::EventFilter { horizontal_arrows: true, ..Default::default() })); // the arrow down goes to what was found
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(hint));
    icon_at(ui, "Search", pos2(r.rect.left() + 17.0, r.rect.center().y), 14.0, if r.has_focus() { P.corona } else { P.muted });
    if full {
        let x = ui.interact(Rect::from_center_size(pos2(r.rect.right() - 15.0, r.rect.center().y), Vec2::splat(24.0)), r.id.with("clear"), Sense::CLICK);
        // asked before: `widget_info` holds the context while a screen reader listens, and asking inside would wait for ever
        let clear = words(ui.ctx()).tx("Limpar", "Clear");
        x.widget_info(|| WidgetInfo::labeled(Role::Button, true, clear));
        icon_at(ui, "X", x.rect.center(), 12.0, if x.hovered() { P.strong } else { P.muted });
        // only what was typed: the second Esc is of who comes next (the window that is open, the page before)
        let esc = r.lost_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if x.clicked() || esc {
            text.clear();
            r.mark_changed();
            r.request_focus();
        }
    }
    r
}

/// Where people find DarkHub. They open in the browser of the person, and only with a click.
pub const LINKS: [(&str, &str, &str); 4] = [("Discord", "Discord", "https://discord.gg/darkhub"), ("Globe", "darkhub.ink", "https://darkhub.ink/"), ("Moon", "DarkOS", "https://darkos.darkhub.ink/"), ("Github", "GitHub", "https://github.com/Pokeralho/darkhub-suite")];
pub fn links(ui: &mut Ui) {
    for (icon, name, url) in LINKS {
        if act(ui, icon, name, true).on_hover_text(url).clicked() {
            crate::sys::open_url(url);
        }
    }
}

/// A link to more: a word and an arrow that moves a little under the mouse.
pub fn more(ui: &mut Ui, text: &str) -> Response {
    let g = text_in(ui, text, theme::medium(12.5), Color32::PLACEHOLDER, 400.0, 1);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 16.0, 24.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, text));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
    let c = P.soft.lerp_to_gamma(P.corona, hot);
    ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, c);
    chevron(ui, pos2(r.right() - 5.0 + 2.0 * hot, r.center().y + 0.5), 0.0, c);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn esc_clears_the_search_and_only_then_goes_on() {
        let mut h = Harness::new_ui_state(|ui, s: &mut (String, u32)| {
            if ui.ctx().cumulative_pass_nr() == 0 {
                egui_extras::install_image_loaders(ui.ctx());
                return theme::install(ui.ctx());
            }
            search(ui, &mut s.0, "Find", 200.0);
            s.1 += u32::from(ui.input(|i| i.key_pressed(egui::Key::Escape)));
        }, ("disk".to_string(), 0));
        h.run_steps(2);
        h.get_by_label("Find").focus();
        h.run_steps(2);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert_eq!(h.state(), &(String::new(), 0));
        assert!(h.get_by_label("Find").is_focused(), "another word can be typed");
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert_eq!(h.state().1, 1);
    }
    #[test]
    fn back_is_first_of_the_page_and_then_of_the_window() {
        use eframe::egui::{Event, Key, Modifiers, PointerButton};
        // (in the inner view, steps the window was asked for, a field)
        let mut h = Harness::new_ui_state(|ui, s: &mut (bool, Vec<bool>, String)| {
            if ui.ctx().cumulative_pass_nr() == 0 {
                egui_extras::install_image_loaders(ui.ctx());
                return theme::install(ui.ctx());
            }
            let name = ui.label("name").id;
            ui.text_edit_singleline(&mut s.2).labelled_by(name);
            if s.0 && inner(ui, "back", "title", "about", |_| ()) {
                s.0 = false;
            }
            s.1.extend(step_keys(ui.ctx()));
        }, (true, vec![], String::new()));
        h.run_steps(3);
        let side = |h: &mut Harness<'_, (bool, Vec<bool>, String)>, button| {
            for pressed in [true, false] {
                h.event(Event::PointerButton { pos: pos2(300.0, 300.0), button, pressed, modifiers: Modifiers::NONE });
                h.run_steps(2);
            }
        };
        side(&mut h, PointerButton::Extra1);
        assert_eq!((h.state().0, h.state().1.len()), (false, 0), "the page took it");
        side(&mut h, PointerButton::Extra1);
        side(&mut h, PointerButton::Extra2);
        h.key_press_modifiers(Modifiers::ALT, Key::ArrowLeft);
        h.run_steps(2);
        assert_eq!(h.state().1, [true, false, true], "the window goes back and forward");
        // Escape in a field only leaves the field
        h.state_mut().0 = true;
        h.get_by_role(Role::TextInput).focus();
        h.run_steps(3);
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.state().0);
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(!h.state().0);
    }

    /// The installer has no guide: its title offers no help that would open nothing.
    #[test]
    fn a_title_only_offers_the_guide_where_there_is_one() {
        let mut h = Harness::new_ui_state(|ui, at: &mut &'static str| {
            if ui.ctx().cumulative_pass_nr() == 0 {
                egui_extras::install_image_loaders(ui.ctx());
                return theme::install(ui.ctx());
            }
            if !at.is_empty() {
                set_here(ui.ctx(), Here { id: at, icon: "Bug", tint: P.text });
            }
            page(ui, "Title", "", |_| ());
        }, "");
        h.run_steps(2);
        assert_eq!(h.query_all_by_role(Role::Button).count(), 0);
        *h.state_mut() = "settings";
        h.run_steps(2);
        assert_eq!(h.query_all_by_role(Role::Button).count(), 1);
    }
    #[test]
    fn the_pieces_answer_to_the_mouse_and_have_a_name() {
        #[derive(Default)]
        struct S {
            tile: u8,
            row: u8,
            inside: u8,
            on: bool,
            tab: u8,
            shown: u8,
            page: u8,
            empty: u8,
            play: u8,
            drop: u8,
        }
        let mut h = Harness::builder().with_size(vec2(1100.0, 900.0)).build_ui_state(
            |ui, s: &mut S| {
                if ui.ctx().cumulative_pass_nr() == 0 {
                    egui_extras::install_image_loaders(ui.ctx());
                    return theme::install(ui.ctx()); // the fonts are there from the next pass on
                }
                page(ui, "Title", "A line", |ui| s.page += u8::from(ui.button("header action").clicked()));
                grid(ui, 250.0, 3, |ui, n| {
                    if tile(ui, "Cpu", P.sky, &format!("Tile {n}"), "about", None).clicked() {
                        s.tile = n as u8;
                    }
                });
                s.row += u8::from(row(ui, "r", "the row", false, 48.0, |ui| {
                    at_right(ui, |ui| s.inside += u8::from(ui.button("inside").clicked()));
                    let r = lines(ui, "A name that is far too long for the place that it has ".repeat(6).trim(), "a line").rect;
                    assert!(r.right() < ui.max_rect().right() + 1.0 && r.width() > 500.0, "{r:?}");
                }).clicked());
                keys(ui, "Ctrl+Shift+F9");
                s.play += u8::from(play(ui, "Play", true).clicked()) + 10 * u8::from(play(ui, "Not now", false).clicked());
                s.drop += u8::from(drop_zone(ui, "Cpu", "Drop", "here").clicked());
                setting(ui, "Cpu", "Setting", "help", |ui| switch(ui, &mut s.on, "Setting"));
                side(ui, &mut s.tab, &[(0, "Cpu", "First"), (1, "Cpu", "Second")], |ui, t| {
                    s.shown = t;
                    ui.label("content");
                });
                empty(ui, "Cpu", "Empty", "why", |ui| s.empty += u8::from(ui.button("way out").clicked()));
            },
            S::default(),
        );
        h.run_steps(3);
        for name in ["header action", "Tile 2. about ", "the row", "inside", "Setting", "Second", "way out", "Play", "Not now", "Drop. here"] {
            let n = h.get_all_by_label(name).last().expect(name);
            n.click();
            h.run_steps(3);
        }
        let s = h.state();
        assert_eq!((s.page, s.tile, s.inside, s.on, s.tab, s.shown, s.empty, s.play, s.drop), (1, 2, 1, true, 1, 1, 1, 1, 1));
        assert_eq!(s.row, 1, "the row answers to its own area only");
        h.get_by_label("help").click();
        h.run_steps(3);
        assert!(!h.state().on, "the words move the switch too");
    }
    #[test]
    fn cards_side_by_side_end_together_and_shrink_again() {
        let mut h = Harness::builder().with_size(vec2(700.0, 600.0)).build_ui_state(
            |ui, lines: &mut usize| {
                grid(ui, 300.0, 2, |ui, n| crate::ui::card(ui, |ui| for _ in 0..if n == 0 { 1 } else { *lines } {
                    ui.label("line");
                }));
                ui.label("after");
            },
            6,
        );
        theme::install(&h.ctx);
        let mut ends = vec![];
        for lines in [6, 2, 6] {
            *h.state_mut() = lines;
            h.run_steps(60);
            let cards: Vec<f32> = h.output().shapes.iter().filter_map(|s| if let Shape::Path(p) = &s.shape { Some(p.visual_bounding_rect().bottom()) } else { None }).collect();
            assert!(cards.len() == 2 && (cards[0] - cards[1]).abs() < 1.0, "{cards:?}");
            let after = h.get_by_label("after").rect().top();
            assert!(after > cards[0] && after < cards[0] + 20.0, "{after} {cards:?}");
            ends.push(after);
        }
        assert!(ends[1] < ends[0] - 40.0 && ends[2] == ends[0], "{ends:?}");
    }

    /// More parts than tabs have room for: one line in the narrowest window, nothing cut, and a line between the groups.
    #[test]
    fn many_parts_stay_on_one_line() {
        const PARTS: [(u8, &str, &str); 15] = [(0, "Cpu", "Visão geral"), (1, "Cpu", "Temperaturas"), (0, "", ""), (2, "Cpu", "Processador"), (3, "Cpu", "Vídeo"), (4, "Cpu", "Memória"), (5, "Cpu", "Discos"), (6, "Cpu", "Rede"), (0, "", ""), (7, "Cpu", "Processos"), (8, "Cpu", "Latência"), (9, "Cpu", "Histórico"), (0, "", ""), (10, "Cpu", "Sensores"), (11, "Cpu", "Placa-mãe")];
        for wide in [828.0, 1240.0] {
            let mut h = Harness::builder().with_size(vec2(wide + 16.0, 600.0)).build_ui_state(
                |ui, tab: &mut u8| {
                    if ui.ctx().cumulative_pass_nr() == 0 {
                        egui_extras::install_image_loaders(ui.ctx());
                        return theme::install(ui.ctx());
                    }
                    side(ui, tab, &PARTS, |ui, t| _ = ui.label(format!("part {t}")));
                },
                0,
            );
            h.run_steps(3);
            let all: Vec<Rect> = PARTS.iter().filter(|p| !p.1.is_empty()).map(|p| h.get_by_label(p.2).rect()).collect();
            let line = wide < 1100.0;
            for (a, b) in all.iter().zip(&all[1..]) {
                assert!(if line { a.top() == b.top() && a.right() <= b.left() + 0.1 } else { a.left() == b.left() && a.bottom() <= b.top() }, "{a:?} {b:?}");
            }
            assert!(all[11].right() <= wide + 8.1 && all.iter().all(|r| r.width() > 40.0), "{all:?}");
            h.get_by_label("Sensores").click();
            h.run_steps(3);
            assert!(*h.state() == 10 && h.query_by_label("part 10").is_some());
        }
    }

    /// A search field in the header has its width in the first frame that is seen.
    #[test]
    fn the_header_does_not_grow_into_place() {
        let mut h = Harness::builder().with_size(vec2(1000.0, 200.0)).build_ui_state(
            |ui, seen: &mut Vec<Rect>| {
                if ui.ctx().cumulative_pass_nr() == 0 {
                    egui_extras::install_image_loaders(ui.ctx());
                    return theme::install(ui.ctx());
                }
                page(ui, "Title", "A line", |ui| {
                    _ = ui.button("action");
                    seen.push(search(ui, &mut String::new(), "Search", 250.0).rect);
                });
            },
            vec![],
        );
        h.run_steps(3);
        assert!(h.state().iter().all(|r| *r == h.state()[0] && r.width() >= 250.0), "{:?}", h.state());
        assert!(h.get_by_label("A line").rect().right() < h.state()[0].left());
    }

    /// The harness listens as a screen reader does.
    #[test]
    fn a_search_with_words_in_it_can_be_cleared() {
        let mut h = Harness::builder().with_size(vec2(400.0, 80.0)).build_ui_state(
            |ui, text: &mut String| {
                if ui.ctx().cumulative_pass_nr() == 0 {
                    egui_extras::install_image_loaders(ui.ctx());
                    return theme::install(ui.ctx());
                }
                search(ui, text, "Search", 250.0);
            },
            String::from("words"),
        );
        h.run_steps(2);
        h.get_by_role(Role::Button).click();
        h.run_steps(2);
        assert!(h.state().is_empty());
    }

    #[test]
    fn cells_fill_the_line_without_leaving_it() {
        let mut h = Harness::builder().with_size(vec2(1000.0, 400.0)).build_ui(|ui| {
            let all = ui.available_rect_before_wrap();
            let mut seen = vec![];
            grid(ui, 240.0, 5, |ui, _| {
                seen.push(ui.max_rect());
                ui.allocate_space(vec2(10.0, 40.0));
            });
            assert_eq!(seen.iter().filter(|r| r.top() == seen[0].top()).count(), 3);
            assert!((seen[2].right() - all.right()).abs() < 0.1 && seen[3].top() >= seen[0].top() + 50.0 && seen[3].left() == seen[0].left());
            seen.clear();
            // 4 columns do not fit: 2 instead, and the wide cell takes the whole line
            spans(ui, 300.0, 4, &[(1, 50.0), (1, 50.0), (2, 60.0), (3, 50.0)], |ui, _| seen.push(ui.max_rect()));
            assert_eq!(seen.iter().map(|r| (r.width() / all.width() * 2.0).round() as u8).collect::<Vec<_>>(), [1, 1, 2, 2]);
            assert!(seen[1].right() <= all.right() + 0.1 && seen[3].top() >= seen[2].top() + 69.9);
        });
        h.run_steps(2);
    }
}
