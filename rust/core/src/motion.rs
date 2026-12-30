//! Movement. Short, easing out, and always starting from where things are, so a change of mind never jumps.
//! Follows Windows' "Animation effects": with it off things still fade but nothing travels.
use desk_model::motion::{Feel, Spring};
use eframe::egui::{self, Context, Id, LayerId, Order, Pos2, Rect, Ui, emath::TSTransform, epaint::ClippedShape, layers::ShapeIdx, pos2, vec2};

pub const FAST: f32 = 0.12;
pub const BASE: f32 = 0.18;
pub const SLOW: f32 = 0.26;

/// Nothing moves until the window asks for it: tests and `--shot` see the final state at once.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Level {
    #[default]
    Off,
    Fades,
    Full,
}

pub fn set(ctx: &Context, level: Level) {
    ctx.data_mut(|d| d.insert_temp(Id::NULL, level));
    ctx.all_styles_mut(|s| s.animation_time = if level == Level::Fades { 0.001 } else { FAST });
}

pub fn of_windows() -> Level {
    // no graphics driver: the processor draws each picture, and what moves would take its time from the work
    if std::env::var_os(crate::window::SOFTWARE).is_some() {
        return Level::Fades;
    }
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut on = windows::core::BOOL(1);
    // SAFETY: the call writes one BOOL
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if on.as_bool() { Level::Full } else { Level::Fades }
}

fn level(ctx: &Context) -> Level {
    ctx.data(|d| d.get_temp(Id::NULL)).unwrap_or_default()
}

/// cubic-bezier(.23, 1, .32, 1): answers at once, then settles.
pub fn out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(5)
}

/// The same springs as on the desktop: told to go back on the way, it slows down and turns instead of starting over.
#[derive(Clone, Copy)]
struct Tween {
    at: Spring,
    to: f32,
    /// How far it had to go when it was told to.
    span: f32,
    moving: bool,
    pass: u64,
}
impl Tween {
    fn rest(at: f32, pass: u64) -> Self {
        Self { at: Spring::at(at), to: at, span: 0.0, moving: false, pass }
    }
}

/// A slow frame (a page opening) must not swallow the movement that starts with it.
fn dt(ctx: &Context) -> f32 {
    ctx.input(|i| i.unstable_dt).min(1.0 / 30.0)
}

/// `rest`: where it starts when it was not on screen in the last pass.
fn tween(ctx: &Context, id: Id, goal: f32, rest: f32, secs: f32) -> f32 {
    let (pass, dt) = (ctx.cumulative_pass_nr(), dt(ctx));
    let (v, moving) = ctx.data_mut(|d| {
        let old = d.get_temp::<Tween>(id).filter(|a| a.pass + 1 >= pass);
        if old.is_none() && goal == rest {
            d.insert_temp(id, Tween::rest(goal, pass));
            return (goal, false);
        }
        let mut a = old.unwrap_or(Tween::rest(rest, pass));
        if a.pass != pass {
            a.moving = a.moving && a.at.step(a.to, Feel { time: secs, calm: 1.0 }, dt, a.span * 0.004);
            a.pass = pass;
        }
        if a.to != goal {
            (a.to, a.span, a.moving) = (goal, (goal - a.at.x).abs().max(a.at.v.abs() * secs * 0.1), true);
        }
        d.insert_temp(id, a);
        (a.at.x, a.moving)
    });
    if moving {
        ctx.request_repaint();
    }
    v
}

/// A place or a size on its way to `goal`. Something that just appeared is already there; `secs` 0 goes there at once.
pub fn to(ctx: &Context, id: Id, goal: f32, secs: f32) -> f32 {
    if level(ctx) != Level::Full {
        return goal;
    }
    if secs <= 0.0 {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(id, Tween::rest(goal, pass)));
        return goal;
    }
    tween(ctx, id, goal, goal, secs)
}

/// Whether Windows lets things move.
pub fn full(ctx: &Context) -> bool {
    level(ctx) == Level::Full
}
/// Whether something may move all the time: a chart that glides. Not while another window is in use, a game for one.
pub fn flows(ctx: &Context) -> bool {
    level(ctx) == Level::Full && ctx.input(|i| i.focused && !i.viewport().minimized.unwrap_or(false))
}

/// 0..1 while `on`; for colours and light.
pub fn on(ctx: &Context, id: Id, on: bool, secs: f32) -> f32 {
    let goal = f32::from(u8::from(on));
    // most widgets are never touched: nothing to remember about them
    if level(ctx) == Level::Off || (!on && ctx.data(|d| d.get_temp::<Tween>(id).is_none())) { goal } else { tween(ctx, id, goal, 0.0, secs).clamp(0.0, 1.0) }
}

/// 0..1 since it came on screen.
pub fn enter(ctx: &Context, id: Id, secs: f32) -> f32 {
    if level(ctx) == Level::Off { 1.0 } else { tween(ctx, id, 1.0, 0.0, secs).clamp(0.0, 1.0) }
}

/// The same for something that grows or turns: there at once when Windows' animation effects are off.
pub fn grow(ctx: &Context, id: Id, secs: f32) -> f32 {
    if level(ctx) == Level::Full { enter(ctx, id, secs) } else { 1.0 }
}

/// 0..1 since `n` changed; 1 when it was there from the start.
pub fn changed(ctx: &Context, id: Id, n: usize) -> f32 {
    if level(ctx) == Level::Off {
        return 1.0;
    }
    let (count, new) = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or(id, (n, 0u32));
        let new = s.0 != n;
        if new {
            *s = (n, s.1 + 1);
        }
        (s.1 as f32, new)
    });
    if new {
        cascade(ctx);
    }
    1.0 - (count - tween(ctx, id.with("t"), count, count, BASE)).clamp(0.0, 1.0)
}

/// The cards of a page arrive one after the other, also those that wait for an answer.
#[derive(Clone, Copy, Default)]
struct Scene {
    page: Option<Id>,
    age: f32,
    pass: u64,
    count: usize,
    /// How many have shown up since the page or the tab opened, and when each of the first ones is due.
    seen: usize,
    born: [f32; 10],
    inside: bool,
}

const STEP: f32 = 0.03;

/// The content was changed for another: its cards arrive again.
fn cascade(ctx: &Context) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Scene>(Id::NULL).seen = 0);
}

/// Once a frame, before the page is drawn. 0..1 since this page opened.
pub fn page(ctx: &Context, page: Id) -> f32 {
    if level(ctx) == Level::Off {
        return 1.0;
    }
    let (pass, dt) = (ctx.cumulative_pass_nr(), dt(ctx));
    let age = ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_default::<Scene>(Id::NULL);
        if s.page != Some(page) {
            *s = Scene { page: Some(page), ..Default::default() };
        } else {
            s.age += dt;
        }
        (s.pass, s.count) = (pass, 0);
        s.age
    });
    if age < BASE {
        ctx.request_repaint();
    }
    out(age / BASE)
}

/// Draws a card in its turn.
pub fn staged<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let pass = ctx.cumulative_pass_nr();
    let e = if level(&ctx) == Level::Off { 1.0 } else {
        ctx.data_mut(|d| {
            let s = d.get_temp_mut_or_default::<Scene>(Id::NULL);
            // the rest of a long list comes with the last one that has a turn, and not before the first ones
            let n = s.count.min(s.born.len() - 1);
            if s.pass != pass || s.inside {
                return 1.0; // another window, or a card in a card
            }
            s.count += 1;
            if n >= s.seen {
                s.born[n] = if n == 0 { s.age } else { (s.born[n - 1] + STEP).max(s.age) };
                s.seen = n + 1;
            }
            out((s.age - s.born[n]) / SLOW)
        })
    };
    if e < 1.0 {
        ctx.request_repaint();
    }
    let inside = |v| ctx.data_mut(|d| std::mem::replace(&mut d.get_temp_mut_or_default::<Scene>(Id::NULL).inside, v));
    let was = inside(true);
    let r = arriving(ui, e, 10.0, add);
    inside(was);
    r
}

/// Fades in while rising `rise` points. `e`: 0..1.
pub fn arriving<R>(ui: &mut Ui, e: f32, rise: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    if e >= 1.0 {
        return add(ui);
    }
    let o = ui.opacity();
    ui.multiply_opacity(e);
    let d = if level(ui.ctx()) == Level::Full { rise * (1.0 - e) } else { 0.0 };
    let r = moved(ui, |_| TSTransform::from_translation(vec2(0.0, d)), |ui| (add(ui), Rect::NOTHING));
    ui.set_opacity(o);
    r
}

/// Only what is seen moves: clicks go by the resting place.
fn moved<R>(ui: &mut Ui, tf: impl FnOnce(Rect) -> TSTransform, add: impl FnOnce(&mut Ui) -> (R, Rect)) -> R {
    let layer = ui.layer_id();
    let first = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
    let (r, rect) = add(ui);
    let tf = tf(rect);
    if tf != TSTransform::IDENTITY {
        ui.ctx().graphics_mut(|g| {
            let l = g.entry(layer);
            let end = l.next_idx();
            l.transform_after_rounding_range(ShapeIdx(first.0.min(end.0)), end, tf);
        });
    }
    r
}

fn scale(about: Pos2, s: f32) -> TSTransform {
    TSTransform::from_translation(about.to_vec2()) * TSTransform::from_scaling(s) * TSTransform::from_translation(-about.to_vec2())
}

/// A button gives in a little under the pointer. `down`: 0..1.
pub fn pressed(ui: &mut Ui, down: f32, add: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    if down <= 0.0 || level(ui.ctx()) != Level::Full {
        return add(ui);
    }
    moved(ui, |r| scale(r.center(), 1.0 - 0.03 * down), |ui| { let r = add(ui); let rect = r.rect; (r, rect) })
}

fn modals() -> Id {
    Id::unique("dh-modals")
}

/// Called by `ui::modal`: the plugin below dims the window and brings the dialog in and out.
pub fn modal(ctx: &Context, id: Id) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Id>>(modals()).push(id));
}

/// Dialogs and menus, once everything of the frame is drawn.
#[derive(Default)]
pub struct Overlays {
    /// Dialogs on screen, with their last picture: that is what fades when they close.
    open: Vec<(Id, Vec<ClippedShape>)>,
    leaving: Vec<(f32, Vec<ClippedShape>)>,
}

impl egui::Plugin for Overlays {
    fn debug_name(&self) -> &'static str {
        "DarkHub overlays"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        hand(&ctx);
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        let mut now: Vec<Id> = ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default(modals())));
        now.dedup();
        let lvl = level(&ctx);
        let dim = on(&ctx, Id::unique("dh-dim"), !now.is_empty(), BASE);
        let all = ctx.content_rect();
        if dim > 0.0 {
            ctx.layer_painter(LayerId::new(Order::Middle, Id::unique("dh-dim"))).rect_filled(all, 0.0, egui::Color32::from_black_alpha((140.0 * dim) as u8));
        }
        if lvl == Level::Off {
            return;
        }
        for (id, shapes) in std::mem::take(&mut self.open) {
            if !now.contains(&id) {
                self.leaving.push((0.0, shapes));
            }
        }
        for id in &now {
            let e = enter(&ctx, id.with("dh-in"), SLOW);
            let layer = LayerId::new(Order::Foreground, *id);
            if lvl == Level::Full {
                ctx.transform_layer_shapes_after_rounding(layer, scale(all.center(), 0.96 + 0.04 * e));
            }
            let shapes = ctx.graphics_mut(|g| g.entry(layer).all_entries().cloned().collect());
            self.open.push((*id, shapes));
        }
        let step = dt(&ctx) / FAST;
        for (n, (t, shapes)) in self.leaving.iter_mut().enumerate() {
            let mut p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("dh-leaving").with(n)));
            p.set_opacity(1.0 - out(*t));
            for s in shapes.iter() {
                p.set_clip_rect(s.clip_rect);
                p.add(s.shape.clone());
            }
            *t += step;
        }
        self.leaving.retain(|l| l.0 < 1.0);
        if !self.leaving.is_empty() {
            ctx.request_repaint();
        }
        if lvl != Level::Full {
            return;
        }
        // lists and menus grow out of what opened them
        let pointer = ctx.input(|i| i.pointer.latest_pos()).unwrap_or_default();
        let menus: Vec<_> = ctx.memory(|m| m.areas().visible_layer_ids().into_iter().filter(|l| l.order == Order::Foreground && !now.contains(&l.id)).filter_map(|l| Some((l, m.area_rect(l.id)?))).collect());
        for (l, r) in menus {
            let e = enter(&ctx, l.id.with("dh-in"), BASE);
            if e < 1.0 {
                let y = if r.center().y < pointer.y { r.bottom() } else { r.top() };
                ctx.transform_layer_shapes_after_rounding(l, scale(pos2(r.left(), y), 0.96 + 0.04 * e));
            }
        }
    }
}

/// The mouse turns into a hand over whatever can be clicked, unless the widget asked for another shape.
fn hand(ctx: &Context) {
    if ctx.output(|o| o.cursor_icon) != egui::CursorIcon::Default {
        return;
    }
    let over: Vec<Id> = ctx.interaction_snapshot(|s| s.hovered.iter().copied().collect());
    // windows and dialogs take clicks and drags all over: they are not a button
    if over.iter().filter_map(|id| ctx.read_response(*id)).any(|r| r.enabled() && r.sense.senses_click() && !r.sense.senses_drag() && r.id != r.layer_id.id.with("move")) {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &Context, time: f64, f: impl FnMut(&mut Ui)) -> bool {
        let input = egui::RawInput { time: Some(time), ..Default::default() };
        let mut o = ctx.run_ui(input, f);
        o.textures_delta.clear();
        o.viewport_output[&egui::ViewportId::ROOT].repaint_delay.is_zero()
    }

    #[test]
    fn moves_turn_back_from_where_they_are_and_then_rest() {
        let ctx = Context::default();
        let id = Id::unique("x");
        let mut v = vec![];
        let mut run = |n: u32, goal: f32| {
            let mut again = false;
            for _ in 0..n {
                let time = v.len() as f64 / 60.0;
                again = frame(&ctx, time, |ui| v.push(to(ui.ctx(), id, goal, BASE)));
            }
            again
        };
        run(3, 0.0);
        set(&ctx, Level::Full);
        run(2, 0.0);
        run(7, 100.0); // half way
        run(30, 0.0);
        assert!(!run(3, 0.0), "still asking for frames at rest");
        let top = v.iter().copied().fold(0.0, f32::max);
        assert!(top > 20.0 && top < 100.0, "{top}");
        assert!(v.windows(2).all(|w| (w[0] - w[1]).abs() < 40.0), "a jump: {v:?}");
        assert_eq!(v.last(), Some(&0.0));
    }

    #[test]
    fn the_mouse_is_a_hand_only_over_what_can_be_clicked() {
        let ctx = Context::default();
        crate::theme::install(&ctx);
        let mut at = [Pos2::ZERO; 3];
        let mut look = |p: Pos2| {
            let mut icon = egui::CursorIcon::None;
            for _ in 0..3 {
                let input = egui::RawInput { events: vec![egui::Event::PointerMoved(p)], ..Default::default() };
                let mut o = ctx.run_ui(input, |ui| {
                    at[0] = ui.button("yes").rect.center();
                    at[1] = ui.add_enabled(false, egui::Button::new("no")).rect.center();
                    at[2] = ui.add(egui::Label::new("text").selectable(false)).rect.center();
                });
                o.textures_delta.clear();
                icon = o.platform_output.cursor_icon;
            }
            (icon, at)
        };
        let at = look(Pos2::ZERO).1;
        use egui::CursorIcon::{Default as Arrow, PointingHand};
        assert_eq!(at.map(|p| look(p).0), [PointingHand, Arrow, Arrow]);
    }

    #[test]
    fn nothing_waits_for_itself() {
        let ctx = Context::default();
        set(&ctx, Level::Full);
        for n in 0..4 {
            frame(&ctx, f64::from(n) / 60.0, |ui| {
                let c = ui.ctx().clone();
                page(&c, Id::unique("p"));
                assert_eq!(to(&c, Id::unique("now"), n as f32, 0.0), n as f32);
                changed(&c, Id::unique("tab"), n as usize);
                modal(&c, Id::unique("m"));
                staged(ui, |ui| ui.label("card"));
                crate::ui::spinner(ui);
            });
        }
    }

    #[test]
    fn no_card_arrives_before_the_one_above_it() {
        let ctx = Context::default();
        set(&ctx, Level::Full);
        let mut seen: Vec<f32> = vec![];
        for n in 0..60 {
            frame(&ctx, f64::from(n) / 60.0, |ui| {
                page(&ui.ctx().clone(), Id::unique("p"));
                seen = (0..14).map(|_| staged(ui, |ui| ui.opacity())).collect();
            });
            assert!(seen.is_sorted_by(|a, b| a >= b), "{seen:?}");
        }
        assert!(seen.iter().all(|e| *e == 1.0), "{seen:?}");
    }

    #[test]
    fn off_is_the_final_state_at_once() {
        let ctx = Context::default();
        frame(&ctx, 0.0, |ui| {
            let c = ui.ctx();
            assert_eq!((to(c, Id::unique("a"), 5.0, SLOW), enter(c, Id::unique("b"), SLOW), page(c, Id::unique("p"))), (5.0, 1.0, 1.0));
        });
    }

    #[test]
    fn the_curve_starts_and_ends_where_it_should() {
        assert_eq!((out(0.0), out(1.0)), (0.0, 1.0));
        assert!((1..=50).all(|i| out(i as f32 / 50.0) >= out((i - 1) as f32 / 50.0)));
    }
}
