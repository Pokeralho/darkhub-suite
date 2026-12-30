//! The overlay over a game: when it is on the screen, where, and the window that draws it. The rules know nothing of
//! Windows, so all of them are tested.
use crate::float;
use crate::frames::{self, Edge};
use crate::glass::{Glass, Place};
use crate::layout::{self, Layout, Now};
use crate::overlay::{Engine, Order};
use crate::say::fill;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{motion, nav, ui};
use eframe::egui::{self, Color32, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---------------------------------------------------------------------- rules
/// Something that can be measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub pid: u32,
    /// "hl2.exe".
    pub exe: String,
    /// What people call it.
    pub name: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    #[default]
    Off,
    /// On, and no game is open.
    Armed,
    /// Sample numbers for a few seconds.
    Preview,
    /// A game opened and did not draw anything yet: nothing is shown over its first screens.
    Waiting,
    /// The program that the shortcut chose: its first numbers are on the way.
    Measuring,
    Live,
    /// The user put it away.
    Hidden,
    /// The game is minimised or behind something.
    Away,
    /// The chosen program draws nothing that can be counted.
    Silent,
}
impl Phase {
    pub fn on_screen(self) -> bool {
        matches!(self, Self::Preview | Self::Measuring | Self::Live | Self::Silent)
    }
}

/// Seconds. Changing windows shows others for an instant.
const BLINK: f64 = 0.3;
/// How long the chosen program has to show its first frame, and how long it is said that it did not.
const FIRST: f64 = 5.0;
const SAID: f64 = 3.0;
/// A known game that shows no frame for this long gets the sensors.
const OPENING: f64 = 8.0;
/// Of the sample numbers.
pub const PREVIEW: f64 = 8.0;

#[derive(Clone, Debug)]
struct Followed {
    who: Program,
    /// A game by the rules. One that only the shortcut chose is given up when it draws nothing.
    known: bool,
    /// The user wants it now: nothing waits in silence for its first frame.
    asked: bool,
    hidden: bool,
    framed: bool,
    since: f64,
    /// The last time its window was on the screen.
    seen: f64,
}
/// What the overlay is doing. `t` is in seconds; `meter`: frames can be measured.
#[derive(Default)]
pub struct Mind {
    pub on: bool,
    game: Option<Followed>,
    preview: f64,
}
impl Mind {
    pub fn who(&self) -> Option<&Program> {
        self.game.as_ref().map(|g| &g.who)
    }
    /// It is followed by the rules, so it ends with them.
    pub fn known(&self) -> bool {
        self.game.as_ref().is_some_and(|g| g.known)
    }
    /// A known game is there. True when it is followed from now on.
    pub fn found(&mut self, who: Program, t: f64) -> bool {
        if !self.on {
            return false;
        }
        if let Some(g) = self.game.as_mut().filter(|g| g.who.pid == who.pid) {
            g.known = true;
            return false;
        }
        self.follow(who, true, t);
        true
    }
    fn follow(&mut self, who: Program, known: bool, t: f64) {
        self.game = Some(Followed { who, known, asked: !known, hidden: false, framed: false, since: t, seen: t });
        self.preview = 0.0;
    }
    /// The shortcut: what is on the screen goes away and what was put away comes back. With neither, the program in front
    /// is measured, and without one the sample shows for a moment. True when another program is followed from now on.
    pub fn press(&mut self, front: Option<Program>, t: f64, meter: bool) -> bool {
        // never from its beginning again: the session would be cut in two
        let same = front.as_ref().is_some_and(|f| self.who().is_some_and(|w| w.pid == f.pid));
        match (self.phase(t, meter), &self.game) {
            (Phase::Preview, _) => self.preview = 0.0,
            (Phase::Live | Phase::Measuring | Phase::Silent, _) => self.hide(true, t),
            (_, Some(g)) if same || t - g.seen < BLINK => self.hide(false, t),
            _ => match front {
                Some(f) => {
                    self.follow(f, false, t);
                    return true;
                }
                None => self.preview = t + PREVIEW,
            },
        }
        false
    }
    /// A button that says "hide" or "show" does that, whatever changed since it was drawn.
    pub fn hide(&mut self, yes: bool, t: f64) {
        if yes {
            self.preview = 0.0;
        }
        if let Some(g) = &mut self.game {
            g.hidden = yes;
            if !yes && !g.framed {
                (g.asked, g.since) = (true, t);
            }
        }
    }
    /// Sample numbers for at least `secs` more; 0 ends them.
    pub fn preview(&mut self, secs: f64, t: f64) {
        self.preview = if secs > 0.0 { self.preview.max(t + secs) } else { 0.0 };
    }
    pub fn left(&self, t: f64) -> f64 {
        (self.preview - t).max(0.0)
    }
    /// The window of the program is on the screen now.
    pub fn seen(&mut self, t: f64) {
        self.game.iter_mut().for_each(|g| g.seen = t);
    }
    pub fn framed(&mut self) {
        self.game.iter_mut().for_each(|g| g.framed = true);
    }
    pub fn has_frames(&self) -> bool {
        self.game.as_ref().is_some_and(|g| g.framed)
    }
    /// The program closed, or the user turned everything off.
    pub fn gone(&mut self) {
        self.game = None;
    }
    /// True when the chosen program is given up.
    pub fn tired(&mut self, t: f64, meter: bool) -> bool {
        let r = meter && self.game.as_ref().is_some_and(|g| !g.known && !g.framed && t - g.since > FIRST + SAID);
        if r {
            self.game = None;
        }
        r
    }
    pub fn phase(&self, t: f64, meter: bool) -> Phase {
        match &self.game {
            Some(g) if !g.hidden && t - g.seen < BLINK => match (g.framed, g.asked, t - g.since) {
                (true, ..) => Phase::Live,
                (_, true, age) if !meter || age <= FIRST => Phase::Measuring,
                (_, true, _) if !g.known => Phase::Silent,
                (_, false, age) if meter && age < OPENING => if t < self.preview { Phase::Preview } else { Phase::Waiting },
                // a game that shows no frame has its sensors at least
                _ => Phase::Live,
            },
            _ if t < self.preview => Phase::Preview,
            Some(g) if g.hidden => Phase::Hidden,
            Some(_) => Phase::Away,
            None if self.on => Phase::Armed,
            None => Phase::Off,
        }
    }
}

/// Whose window is in front.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Front {
    Game,
    /// The overlay itself, or its panel.
    Glass,
    /// The lock screen, a question of Windows, the moment between two windows.
    Nobody,
    Other,
}
/// The game can be seen: it is in front, or nothing is over it while something else is used on another monitor.
/// `game`: the monitor of its window, none while it is minimised. `over`: another window covers it where the overlay goes.
pub fn in_sight(front: Front, game: Option<isize>, other: isize, over: bool) -> bool {
    match front {
        Front::Nobody => false,
        Front::Game => game.is_some(),
        Front::Glass => game.is_some() && !over,
        Front::Other => !over && game.is_some_and(|g| g != other),
    }
}

/// Points between the overlay and the edges of the screen, for a corner chosen with a click. A bar that hangs from the
/// edge touches it.
pub fn margin(corner: &str, shape: &str) -> Vec2 {
    let (v, h) = corner.split_at_checked(1).unwrap_or(("t", "l"));
    let of = |c: &str, start: &str, end: &str, m: f32| if c == start { m } else if c == end { -m } else { 0.0 };
    vec2(of(h, "l", "r", 16.0), of(v, "t", "b", if shape == "notch" { 0.0 } else { 16.0 }))
}
/// Top left corner of a box of `size` points, in pixels of the desktop. It never leaves the area, as far as it fits.
pub fn spot(area: [i32; 4], dpi: f32, size: Vec2, corner: &str, offset: Vec2) -> [i32; 2] {
    let all = vec2((area[2] - area[0]) as f32, (area[3] - area[1]) as f32) / dpi;
    let room = (all - size).max(Vec2::ZERO);
    let at = float::place(Rect::from_min_size(pos2(0.0, 0.0), all), size, corner, offset).to_vec2().clamp(Vec2::ZERO, room);
    [area[0] + (at.x * dpi).round() as i32, area[1] + (at.y * dpi).round() as i32]
}
/// The corner and the distance from it of a box that was dropped at `at`: the third of the screen where its middle is.
/// Close to where a click on that corner puts it, that is where it goes.
pub fn dropped(area: [i32; 4], dpi: f32, size: Vec2, shape: &str, at: [i32; 2]) -> (&'static str, Vec2) {
    let all = vec2((area[2] - area[0]) as f32, (area[3] - area[1]) as f32) / dpi;
    let to = vec2((at[0] - area[0]) as f32, (at[1] - area[1]) as f32) / dpi;
    let to = to.clamp(Vec2::ZERO, (all - size).max(Vec2::ZERO));
    let mid = (to + size / 2.0) / all;
    let third = |v: f32| if v < 1.0 / 3.0 { 0 } else if v < 2.0 / 3.0 { 1 } else { 2 };
    let corner = match (third(mid.y), third(mid.x)) {
        (0, 0) => "tl",
        (0, 1) => "tc",
        (0, _) => "tr",
        (1, 0) => "ml",
        (1, 2) => "mr",
        (1, _) if mid.x < 0.5 => "ml",
        (1, _) => "mr",
        (_, 0) => "bl",
        (_, 1) => "bc",
        _ => "br",
    };
    let flush = float::place(Rect::from_min_size(pos2(0.0, 0.0), all), size, corner, Vec2::ZERO).to_vec2();
    let (free, usual) = ((to - flush).round(), margin(corner, shape));
    let snap = |v: f32, m: f32| if (v - m).abs() <= 8.0 { m } else { v };
    (corner, vec2(snap(free.x, usual.x), snap(free.y, usual.y)))
}

// --------------------------------------------------------------------- window
/// A line beside the layout.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Tag {
    #[default]
    None,
    /// These are samples, and this is how to close them. They go by themselves in so many seconds; 0: it is not said.
    Preview(u32),
    /// The shortcuts, in the first seconds.
    Hint,
    Note(String),
}
/// What is on the screen. The engine puts another one in its place; the window only takes it.
#[derive(Clone)]
pub struct Show {
    pub visible: bool,
    pub layout: Arc<Layout>,
    pub scale: f32,
    pub opacity: f32,
    pub now: Arc<Now>,
    /// Of the monitor, or of the inside of the game's window. In pixels.
    pub area: [i32; 4],
    pub dpi: f32,
    pub tag: Tag,
    /// The two shortcuts. Empty: there is none, or Windows did not give it.
    pub keys: [Arc<str>; 2],
    pub t: I18n,
}

pub struct Hud {
    glass: Glass,
    show: Arc<Mutex<Arc<Show>>>,
}
impl Hud {
    pub fn open(e: Arc<Engine>, first: Show) -> Self {
        let show = Arc::new(Mutex::new(Arc::new(first)));
        let (from, mut state) = (show.clone(), State::default());
        let glass = Glass::open("DarkHub Overlay", Place { hidden: true, ..Default::default() }, move |ui, place| {
            let s = from.lock().unwrap_or_else(|e| e.into_inner()).clone();
            paint(ui, place, &s, &mut state, &e);
        });
        Self { glass, show }
    }
    pub fn show(&self, s: Show) {
        *self.show.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(s);
        self.glass.wake();
    }
    pub fn alive(&self) -> bool {
        self.glass.alive()
    }
    pub fn cost(&self) -> u32 {
        self.glass.cost()
    }
}

/// What the window remembers between two frames.
#[derive(Default)]
struct State {
    visible: bool,
    /// When it last appeared or went away, and how much of it was there then.
    turn: f64,
    from: f32,
    edge: Edge,
    /// Size of the layout and of the line beside it, and where the line begins, from the corner of the layout.
    size: Vec2,
    line: Vec2,
    to: Vec2,
    /// How much smaller than asked, and for what: a layout as big as the game's window would go out of it.
    less: f32,
    of: Option<(Arc<Layout>, f32, f32, [i32; 4])>,
    /// Being dragged: the mouse and the layout when it began.
    grab: Option<([i32; 2], [i32; 2])>,
    held: f64,
}
const LINE: f32 = 30.0;
const GAP: f32 = 6.0;
/// Where the line goes, from the corner `at` of a layout of `size` that is in a part of the screen of `all`: beside it, on
/// the side of the middle of the screen, and never out of that part.
fn beside(all: Vec2, at: Vec2, size: Vec2, wide: f32, low: bool, side: f32) -> Vec2 {
    let x = (at.x + (size.x - wide) * side).clamp(0.0, (all.x - wide).max(0.0));
    let (over, under) = (at.y - GAP - LINE, at.y + size.y + GAP);
    let (first, other) = if low { (over, under) } else { (under, over) };
    let fits = |y: f32| y >= 0.0 && y + LINE <= all.y;
    let y = if fits(first) || !fits(other) { first.clamp(0.0, (all.y - LINE).max(0.0)) } else { other };
    (vec2(x, y) - at).round()
}

fn paint(ui: &mut Ui, place: &mut Place, s: &Show, st: &mut State, e: &Engine) {
    let now = ui.input(|i| i.time);
    let part = |st: &State| ((now - st.turn) / 0.17).clamp(0.0, 1.0) as f32;
    let alpha = |st: &State| if st.visible { st.from + (1.0 - st.from) * motion::out(part(st)) } else { st.from * (1.0 - part(st)) };
    if s.visible != st.visible {
        (st.from, st.turn) = (alpha(st), now);
        st.visible = s.visible;
    }
    place.alpha = alpha(st);
    place.hidden = !st.visible && place.alpha <= 0.0;
    if place.hidden {
        st.grab = None;
        return;
    }
    if part(st) < 1.0 {
        ui.ctx().request_repaint();
    }
    let sample = matches!(s.tag, Tag::Preview(_));
    place.scale = s.dpi;
    place.through = !sample;
    let l = &s.layout;
    let (low, side) = (l.anchor.starts_with('b'), match l.anchor.as_bytes().get(1) {
        Some(b'c') => 0.5,
        Some(b'r') => 1.0,
        _ => 0.0,
    });
    let all = vec2((s.area[2] - s.area[0]) as f32, (s.area[3] - s.area[1]) as f32) / s.dpi;
    if !st.of.as_ref().is_some_and(|o| Arc::ptr_eq(&o.0, l) && (o.1, o.2, o.3) == (s.scale, s.dpi, s.area)) {
        (st.less, st.of) = (1.0, Some((l.clone(), s.scale, s.dpi, s.area)));
    }
    // the layout keeps its place whatever is beside it. One that is being dragged keeps the line as it was
    if s.tag == Tag::None {
        st.to = Vec2::ZERO;
    } else if st.grab.is_none() {
        let at = spot(s.area, s.dpi, st.size, &l.anchor, vec2(l.offset_x, l.offset_y));
        st.to = beside(all, vec2((at[0] - s.area[0]) as f32, (at[1] - s.area[1]) as f32) / s.dpi, st.size, st.line.x, low, side);
    }
    let own = (-st.to).max(Vec2::ZERO);
    let beside = st.to + own;
    let inside = |ui: &mut Ui, at: Vec2, add: &mut dyn FnMut(&mut Ui)| ui.scope_builder(UiBuilder::new().max_rect(Rect::from_min_size(at.to_pos2(), Vec2::splat(4000.0))), |ui| add(ui));
    let was = (st.size, st.line);
    let edge = s.now.frames.is_some().then(|| st.edge.at(frames::real(), &s.now.trace)).filter(|_| !sample);
    inside(ui, own, &mut |ui| st.size = layout::draw(ui, l, &s.t, &s.now, s.scale * st.less, s.opacity, edge).rect.size().ceil());
    // only smaller, or a number that grows by a digit would change it back and forth
    let most = (all / st.size.max(Vec2::splat(1.0))).min_elem();
    if most < 1.0 && st.less > 0.3 {
        st.less = (st.less * most * 20.0).floor().max(6.0) / 20.0;
        ui.ctx().request_discard("the layout did not fit");
    }
    st.line = Vec2::ZERO;
    if s.tag != Tag::None {
        inside(ui, beside, &mut |ui| st.line = line(ui, s, e, all.x));
    }
    if was != (st.size, st.line) {
        ui.ctx().request_discard("the overlay was measured");
    }
    place.size = st.size.max(own + st.size).max(if s.tag == Tag::None { Vec2::ZERO } else { beside + st.line });
    let slide = if motion::of_windows() == motion::Level::Full { (1.0 - place.alpha) * 8.0 * if low { 1.0 } else { -1.0 } } else { 0.0 };
    let mut at = spot(s.area, s.dpi, st.size, &l.anchor, vec2(l.offset_x, l.offset_y));
    if sample {
        drag(ui, s, st, e, Rect::from_min_size(own.to_pos2(), st.size), &mut at);
        // it waits for a mouse that is doing something with it, not for one that was left there
        let busy = ui.input(|i| i.pointer.any_down() || i.pointer.has_pointer() && i.pointer.delta() != Vec2::ZERO);
        if st.visible && busy && now - st.held > 1.0 {
            st.held = now;
            e.send(Order::Preview(3.0));
        }
    } else {
        st.grab = None;
    }
    place.at = [at[0] - (own.x * s.dpi).round() as i32, at[1] + ((slide - own.y) * s.dpi).round() as i32];
    // a graph glides between two readings; numbers wait for the next one
    if edge.is_some() && l.widgets.iter().any(|w| !w.hidden && w.series.iter().any(|s| s.source == "frametime")) {
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}
/// The sample goes where the mouse takes it, and that is where the overlay will be.
fn drag(ui: &mut Ui, s: &Show, st: &mut State, e: &Engine, r: Rect, at: &mut [i32; 2]) {
    let resp = ui.interact(r, ui.scope_id().with("drag"), Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
    // the window moves with it: only the place on the desktop says how far
    let mut p = windows::Win32::Foundation::POINT::default();
    if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) }.is_err() {
        return;
    }
    if resp.drag_started() {
        st.grab = Some(([p.x, p.y], *at));
    }
    let Some((mouse, first)) = st.grab else { return };
    *at = [first[0] + p.x - mouse[0], first[1] + p.y - mouse[1]];
    if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
        st.grab = None;
        if (p.x - mouse[0]).abs() + (p.y - mouse[1]).abs() > 3 {
            let (corner, to) = dropped(s.area, s.dpi, st.size, &s.layout.theme.shape, *at);
            e.change(|c| {
                let mut l = c.look();
                (l.corner, l.x, l.y) = (corner.into(), to.x, to.y);
                c.set_look(&l);
            });
        }
    }
    ui.ctx().request_repaint();
}
/// The line beside the layout, not wider than `most`. Returns its size.
fn line(ui: &mut Ui, s: &Show, e: &Engine, most: f32) -> Vec2 {
    let t = &s.t;
    let slot = ui.painter().add(egui::Shape::Noop);
    // a game in a small window: only what matters the most
    let narrow = most < 440.0;
    let out = ui.horizontal(|ui| {
        ui.set_min_height(LINE);
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.add_space(11.0);
        let text = |ui: &mut Ui, s: &str, c: Color32| ui.label(egui::RichText::new(s).font(theme::medium(12.5)).color(c));
        match &s.tag {
            Tag::Preview(left) => {
                ui::icon(ui, "Eye", 14.0, P.corona);
                let word = if *left == 0 { t.tx("Prévia", "Preview").into() } else { fill(t.tx("Prévia, some em {n} s", "Preview, gone in {n} s"), &[("n", &left.to_string())]) };
                text(ui, &word, P.strong);
                ui.add_space(2.0);
                if !s.keys[0].is_empty() && !narrow {
                    keys(ui, &s.keys[0]);
                    text(ui, t.tx("fecha", "closes"), P.soft);
                    ui.add_space(2.0);
                }
                if soft(ui, "DarkHubMark", "DarkHub", t.tx("Abrir o DarkHub", "Open DarkHub")) {
                    nav::call("overlay", "");
                }
                if soft(ui, "X", "", t.tx("Fechar a prévia", "Close the preview")) {
                    e.send(Order::Preview(0.0));
                }
                ui.add_space(-6.0);
            }
            Tag::Hint => {
                for (k, word) in s.keys.iter().zip([t.tx("esconde", "hides"), t.tx("ajusta", "adjusts")]).filter(|x| !x.0.is_empty()).take(if narrow { 1 } else { 2 }) {
                    keys(ui, k);
                    text(ui, word, P.soft);
                    ui.add_space(4.0);
                }
                ui.add_space(-4.0);
            }
            Tag::Note(n) => {
                // the name of a game or an error can be longer than the window of the game: the page has it whole
                let g = ui::text_in(ui, n, theme::medium(12.5), P.strong, most - 30.0, 1);
                let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, n));
                ui.painter().galley(r.min, g, P.strong);
            }
            Tag::None => {}
        }
        ui.add_space(11.0);
    });
    let r = out.response.rect;
    ui.painter().set(slot, ui::plate(r, Color32::from_rgb(14, 13, 11).gamma_multiply(0.94), Color32::from_white_alpha(38)));
    r.size().ceil()
}
/// A shortcut as small text: over a game it is not the first thing to look at.
fn keys(ui: &mut Ui, keys: &str) {
    ui.spacing_mut().item_spacing.x = 3.0;
    for k in keys.split('+').filter(|k| !k.is_empty()) {
        let g = ui::text_in(ui, k, theme::mono(10.5), P.text, 80.0, 1);
        let (r, _) = ui.allocate_exact_size(vec2((g.size().x + 10.0).max(20.0), 19.0), Sense::hover());
        ui.painter().rect(r, 5.0, Color32::from_white_alpha(18), Stroke::new(1.0, Color32::from_white_alpha(40)), StrokeKind::Inside);
        ui.painter().galley(r.center() - g.size() / 2.0, g, P.text);
    }
    ui.spacing_mut().item_spacing.x = 8.0;
}
/// A button as small as the line. `name` says what it does when the picture and its word do not.
fn soft(ui: &mut Ui, icon: &'static str, word: &str, name: &str) -> bool {
    let g = ui::text_in(ui, word, theme::medium(12.5), P.text, 120.0, 1);
    let more = if word.is_empty() { 0.0 } else { g.size().x + 11.0 };
    let (r, resp) = ui.allocate_exact_size(vec2(24.0 + more, 22.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered(), motion::FAST);
    ui.painter().rect_filled(r, 6.0, Color32::from_white_alpha((14.0 + 30.0 * hot) as u8));
    ui::icon_at(ui, icon, pos2(r.left() + 12.0, r.center().y), 13.0, P.corona);
    ui.painter().galley(pos2(r.left() + 23.0, r.center().y - g.size().y / 2.0), g, P.text);
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::shots;
    /// A group of frames of a game at about 144 FPS, with a stutter now and then.
    fn group(w: &mut frames::Window, at: f64, n: i32) -> Arc<Now> {
        let one = |i: i32| frames::Frame { ms: if n % 14 == 9 && i == 5 { 21.0 } else { 6.8 + f64::from((i * 7 + n * 3) % 5) * 0.08 }, ..Default::default() };
        w.add(at, &(0..18).map(one).collect::<Vec<_>>());
        Arc::new(Now { frames: w.stats(), trace: w.trace(), ..Now::clone(&layout::SAMPLE) })
    }
    /// The real window, outside of every monitor: it is in its corner, shows what it is given, hides and ends when it is told.
    #[test]
    fn a_window_does_what_it_is_told() {
        use std::time::Instant;
        let until = |ok: &dyn Fn() -> bool| {
            let t = Instant::now();
            while !ok() && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(5));
            }
            ok()
        };
        let made = |id: &str| {
            let l = layout::ready(id);
            let m = margin(&l.anchor, &l.theme.shape);
            Arc::new(Layout { offset_x: m.x, offset_y: m.y, ..l })
        };
        let mut show = Show { visible: true, layout: made("dh-compact"), scale: 1.0, opacity: 1.0, now: layout::SAMPLE.clone(), area: [-9000, -9000, -7000, -8000], dpi: 1.0, tag: Tag::None, keys: ["Ctrl+Shift+F9".into(), "".into()], t: I18n::new(dh_core::i18n::Lang::Pt) };
        let h = Hud::open(Arc::default(), show.clone());
        // it slides into its place
        assert!(until(&|| h.glass.at().is_some_and(|r| r[..2] == [-8984, -8984])), "{:?}", h.glass.at());
        // a game at 144 FPS: the graph moves by itself between two readings
        let mut w = frames::Window::default();
        for n in 0..8 {
            show.now = group(&mut w, frames::real(), n);
            h.show(show.clone());
            std::thread::sleep(Duration::from_millis(if n < 7 { 125 } else { 0 }));
        }
        assert!(h.cost() > 0 && h.alive());
        println!("one frame of the overlay: {:.2} ms", f64::from(h.cost()) / 1000.0);
        // another layout, in another corner: a bar that hangs from the edge
        show.layout = made("dh-bar");
        h.show(show.clone());
        assert!(until(&|| h.glass.at().is_some_and(|r| r[1] == -9000 && (r[0] + r[2] + 16000).abs() < 3)), "{:?}", h.glass.at());
        show.visible = false;
        h.show(show);
        assert!(until(&|| h.glass.at().is_none()));
        let t = Instant::now();
        drop(h);
        assert!(t.elapsed() < Duration::from_millis(500), "{:?}", t.elapsed());
    }
    /// The window with each line beside the layout: it keeps the layout in its corner whatever is there, and it is as big
    /// as both. With a folder in `DH_RASTER`, pictures of them.
    #[test]
    fn what_is_beside_the_layout() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let e = Engine::default();
        let area = [-1080, -672, 0, 1248];
        let mut last = Vec2::ZERO;
        for (name, id, tag) in [("none", "dh-compact", Tag::None), ("preview", "dh-compact", Tag::Preview(12)), ("hint", "dh-compact", Tag::Hint), ("note", "dh-pill", Tag::Note("Medindo Half-Life 2…".into())), ("low", "dh-stream", Tag::Preview(0))] {
            let sample = matches!(tag, Tag::Preview(_));
            let mut l = layout::ready(id);
            let m = margin(&l.anchor, &l.theme.shape);
            (l.offset_x, l.offset_y) = (m.x, m.y);
            let mut w = frames::Window::default();
            let live = (0..40).map(|n| group(&mut w, frames::real() - 125.0 * f64::from(39 - n), n)).last().unwrap();
            let show = Show { visible: true, layout: Arc::new(l.clone()), scale: 1.0, opacity: 1.0, now: if sample { layout::SAMPLE.clone() } else { live }, area, dpi: 1.5, tag: tag.clone(), keys: ["Ctrl+Shift+F9".into(), "Ctrl+Shift+F10".into()], t: t.clone() };
            let (mut st, mut place) = (State::default(), Place::default());
            let size = [840, 420];
            let px = shots::frame(size, 1.5, |ui| {
                float::scene(ui.painter(), ui.max_rect(), float::Sky::Dusk);
                paint(ui, &mut place, &show, &mut st, &e);
            });
            shots::save(&format!("hud-{name}"), size, &px);
            let own = spot(area, 1.5, st.size, &l.anchor, vec2(l.offset_x, l.offset_y));
            // the corner of the layout, wherever the window begins
            let below = if l.anchor.starts_with('b') && tag != Tag::None { ((LINE + GAP) * 1.5) as i32 } else { 0 };
            assert_eq!(place.at[1] + below, own[1], "{name}");
            assert!(place.at[0] >= area[0] && place.at[0] + (place.size.x * 1.5) as i32 <= area[2], "{name}: it stays on its monitor");
            assert_eq!((place.through, place.hidden), (!sample, false));
            assert_eq!(st.line == Vec2::ZERO, tag == Tag::None);
            if id == "dh-compact" {
                assert!(last == Vec2::ZERO || last == st.size, "the line changes nothing of the layout");
                last = st.size;
            }
        }
    }
    /// The whole window, with the line and all, for a place and what is in it.
    fn drawn(id: &str, corner: &str, area: [i32; 4], dpi: f32, tag: Tag) -> ([i32; 4], State) {
        let mut l = layout::ready(id);
        l.anchor = corner.into();
        let m = margin(corner, &l.theme.shape);
        (l.offset_x, l.offset_y) = (m.x, m.y);
        let show = Show { visible: true, layout: Arc::new(l), scale: 1.0, opacity: 1.0, now: layout::SAMPLE.clone(), area, dpi, tag, keys: ["Ctrl+Shift+F9".into(), "Ctrl+Shift+F10".into()], t: I18n::new(dh_core::i18n::Lang::Pt) };
        let (mut st, mut place, e) = (State::default(), Place::default(), Engine::default());
        shots::frame([64, 64], dpi, |ui| paint(ui, &mut place, &show, &mut st, &e));
        let to = [0, 1].map(|a| place.at[a] + (place.size[a] * dpi).round() as i32);
        ([place.at[0], place.at[1], to[0], to[1]], st)
    }
    /// Whatever the window of the game, the monitor and its scale are, nothing goes out: beside it is another monitor.
    #[test]
    fn nothing_leaves_the_area() {
        let long = || Tag::Note(format!("Medindo {}…", "The Legend of a Very Long Name ".repeat(9)));
        let areas = [([0, 0, 1920, 1080], 1.0), ([-1080, -672, 0, 1248], 1.0), ([-1080, -672, 0, 1248], 2.0), ([100, 100, 420, 290], 1.0), ([100, 100, 740, 460], 1.5), ([0, 0, 1366, 768], 2.0)];
        for (area, dpi) in areas {
            for id in layout::READY.map(|r| r.0) {
                for corner in ["tl", "tr", "bc", "br", "ml"] {
                    for tag in [Tag::None, Tag::Hint, long(), Tag::Preview(12)] {
                        let ([l, t, r, b], st) = drawn(id, corner, area, dpi, tag.clone());
                        assert!(l >= area[0] - 1 && t >= area[1] - 1 && r <= area[2] + 1 && b <= area[3] + 1, "{id} {corner} {tag:?} in {area:?} at {dpi}: {:?}, {}", [l, t, r, b], st.less);
                    }
                }
            }
        }
        // there is room: as big as asked
        assert_eq!(drawn("dh-compact", "tl", areas[0].0, 1.0, Tag::None).1.less, 1.0);
        assert!(drawn("dh-bar", "tc", areas[3].0, 1.0, Tag::None).1.less < 1.0);
    }
    #[test]
    fn the_line_goes_where_there_is_room() {
        let (all, size) = (vec2(800.0, 400.0), vec2(200.0, 100.0));
        assert_eq!(beside(all, vec2(16.0, 16.0), size, 300.0, false, 0.0), vec2(0.0, 106.0));
        assert_eq!(beside(all, vec2(584.0, 284.0), size, 300.0, true, 1.0), vec2(-100.0, -36.0));
        // wider than what is left at the side of the layout; no room under it; no room at all
        assert_eq!(beside(all, vec2(100.0, 16.0), size, 750.0, false, 0.0), vec2(-50.0, 106.0));
        assert_eq!(beside(all, vec2(16.0, 280.0), size, 300.0, false, 0.0), vec2(0.0, -36.0));
        assert_eq!(beside(vec2(300.0, 120.0), vec2(16.0, 10.0), size, 300.0, false, 0.0), vec2(-16.0, 80.0));
    }
    fn game(pid: u32) -> Program {
        Program { pid, exe: format!("g{pid}.exe"), name: format!("Game {pid}") }
    }
    #[test]
    fn a_game_from_its_start_to_its_end() {
        let mut m = Mind::default();
        assert_eq!(m.phase(0.0, true), Phase::Off);
        assert!(!m.found(game(1), 0.0), "turned off, a game that opens changes nothing");
        m.on = true;
        assert_eq!(m.phase(0.0, true), Phase::Armed);
        assert!(m.found(game(1), 10.0) && !m.found(game(1), 10.5));
        // nothing over the logos; the first frame brings the numbers
        m.seen(12.0);
        assert_eq!(m.phase(12.0, true), Phase::Waiting);
        assert_eq!(m.phase(12.0, false), Phase::Live, "with nothing to measure frames, the sensors at once");
        m.framed();
        assert_eq!(m.phase(12.0, true), Phase::Live);
        // another window for an instant is nothing; for longer it goes away and comes back
        assert_eq!(m.phase(12.2, true), Phase::Live);
        assert_eq!(m.phase(13.0, true), Phase::Away);
        m.seen(14.0);
        assert_eq!(m.phase(14.0, true), Phase::Live);
        m.gone();
        assert_eq!(m.phase(14.0, true), Phase::Armed);
        // a game that never shows a frame still gets its sensors
        m.found(game(2), 20.0);
        m.seen(28.5);
        assert_eq!(m.phase(28.5, true), Phase::Live);
        assert!(!m.tired(60.0, true), "a known game is not given up");
        // nor when the shortcut asked for it before its first frame
        m.seen(60.0);
        m.press(None, 60.0, true);
        m.press(None, 60.1, true);
        m.seen(60.1);
        assert_eq!(m.phase(60.1, true), Phase::Measuring);
        m.seen(69.0);
        assert!(!m.tired(69.0, true) && m.phase(69.0, true) == Phase::Live);
        // another game in front takes its place
        assert!(m.found(game(3), 70.0) && m.who() == Some(&game(3)));
    }
    /// What a button says is what it does: the state may have changed since the page drew it.
    #[test]
    fn buttons_say_what_they_do() {
        let mut m = Mind { on: true, ..Default::default() };
        m.found(game(1), 0.0);
        m.framed();
        // the game went to the background: a shortcut would show the sample, a button that says "hide" hides
        m.hide(true, 5.0);
        assert_eq!((m.phase(5.0, true), m.left(5.0)), (Phase::Hidden, 0.0));
        m.seen(6.0);
        assert_eq!(m.phase(6.0, true), Phase::Hidden, "it stays put away when the game comes back");
        m.hide(false, 6.0);
        assert_eq!(m.phase(6.0, true), Phase::Live);
        m.gone();
        m.hide(false, 7.0);
        assert_eq!(m.phase(7.0, true), Phase::Armed, "with no game there is nothing to show");
    }
    #[test]
    fn the_shortcut_only_shows_and_hides() {
        let mut m = Mind { on: true, ..Default::default() };
        m.found(game(1), 0.0);
        m.framed();
        m.seen(1.0);
        assert!(!m.press(Some(game(1)), 1.0, true));
        assert_eq!(m.phase(1.0, true), Phase::Hidden);
        m.press(Some(game(1)), 1.1, true);
        assert_eq!(m.phase(1.1, true), Phase::Live);
        // on the other monitor another program is in front: it is still the game's overlay that goes and comes
        m.press(Some(game(9)), 1.1, true);
        assert_eq!((m.phase(1.1, true), m.who().unwrap().pid), (Phase::Hidden, 1));
        m.press(None, 1.2, true);
        assert_eq!(m.phase(1.2, true), Phase::Live);
        // before the first frame it does not wait any more
        m.found(game(2), 5.0);
        m.press(Some(game(2)), 5.1, true);
        assert_eq!(m.phase(5.1, true), Phase::Measuring);
        // the same program is never followed from its beginning again, even when nobody saw its window lately
        m.framed();
        assert!(!m.press(Some(game(2)), 8.0, true) && m.has_frames() && m.phase(8.0, true) == Phase::Away);
        // with the game out of sight, the program in front
        assert!(m.press(Some(game(7)), 9.0, true) && m.who() == Some(&game(7)));
        assert!(!m.known(), "it was the shortcut that chose it");
        assert!(!m.found(game(7), 9.1) && m.known(), "and now it is also a game of the library");
    }
    #[test]
    fn a_program_chosen_with_the_shortcut() {
        // also with the overlay turned off
        let mut m = Mind::default();
        assert!(m.press(Some(game(4)), 0.0, true));
        assert_eq!(m.phase(0.0, true), Phase::Measuring);
        m.seen(5.5);
        assert_eq!(m.phase(5.5, true), Phase::Silent);
        assert!(!m.tired(5.5, true) && m.tired(8.5, true));
        assert_eq!(m.phase(8.5, true), Phase::Off);
        // the meter is still on its way: nobody is given up for that
        m.press(Some(game(4)), 10.0, false);
        m.seen(30.0);
        assert!(!m.tired(30.0, false) && m.phase(30.0, false) == Phase::Measuring);
    }
    #[test]
    fn the_sample() {
        let mut m = Mind { on: true, ..Default::default() };
        m.press(None, 0.0, true);
        assert_eq!((m.phase(1.0, true), m.phase(PREVIEW + 0.1, true)), (Phase::Preview, Phase::Armed));
        m.press(None, 2.0, true);
        assert_eq!(m.phase(2.0, true), Phase::Armed, "a second press closes it");
        m.preview(20.0, 0.0);
        m.preview(3.0, 1.0);
        assert_eq!(m.left(1.0), 19.0, "it is never cut short");
        // a game ends it, and shows its own numbers
        m.found(game(1), 2.0);
        m.framed();
        assert_eq!((m.phase(2.0, true), m.left(2.0)), (Phase::Live, 0.0));
        // the game is minimised: the sample can be seen
        m.preview(5.0, 10.0);
        assert_eq!(m.phase(10.0, true), Phase::Preview);
        m.preview(0.0, 10.0);
        assert_eq!(m.phase(10.0, true), Phase::Away);
        // a game that did not draw anything yet does not swallow the button
        m.found(game(2), 20.0);
        assert_eq!(m.phase(20.1, true), Phase::Waiting);
        m.preview(5.0, 20.1);
        assert_eq!(m.phase(20.1, true), Phase::Preview);
    }
    /// The sample goes by itself also with the mouse left on it; one that moves or drags keeps it a little longer.
    #[test]
    fn the_sample_does_not_stay_for_a_mouse_that_rests() {
        use egui::{Event, PointerButton, RawInput};
        let e = Engine::default();
        let orders = e.listen();
        let l = Arc::new(layout::ready("dh-compact"));
        let mut show = Show { visible: true, layout: l, scale: 1.0, opacity: 1.0, now: layout::SAMPLE.clone(), area: [-9000, -9000, -7000, -8000], dpi: 1.0, tag: Tag::Preview(9), keys: ["".into(), "".into()], t: I18n::new(dh_core::i18n::Lang::Pt) };
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        theme::install(&ctx);
        let (mut st, mut place) = (State::default(), Place::default());
        let mut pass = |time: f64, show: &Show, events: Vec<Event>| {
            // the fonts are there from the second pass on
            for (time, events) in [(time - 0.001, vec![]), (time, events)] {
                let mut o = ctx.run_ui(RawInput { time: Some(time), events, screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), Vec2::splat(4000.0))), ..Default::default() }, |ui| if ui.input(|i| i.time) > 1.0 { paint(ui, &mut place, show, &mut st, &e) });
                o.textures_delta.clear();
            }
            orders.try_iter().filter(|o| matches!(o, Order::Preview(s) if *s > 0.0)).count()
        };
        let at = |x: f32| vec![Event::PointerMoved(pos2(x, 60.0))];
        pass(1.0, &show, vec![]);
        assert_eq!(pass(2.5, &show, at(40.0)), 0, "it was there already");
        assert_eq!((pass(3.0, &show, at(50.0)), pass(3.5, &show, at(60.0))), (1, 0), "it moves: once a second is enough");
        assert_eq!((pass(5.0, &show, vec![]), pass(7.0, &show, vec![])), (0, 0), "it rests");
        assert_eq!(pass(9.0, &show, at(70.0)), 1);
        let press = |pressed| vec![Event::PointerButton { pos: pos2(70.0, 60.0), button: PointerButton::Primary, pressed, modifiers: Default::default() }];
        assert_eq!((pass(11.0, &show, press(true)), pass(13.0, &show, vec![])), (1, 1), "a hand on it");
        assert_eq!((pass(13.5, &show, press(false)), pass(16.0, &show, vec![])), (0, 0));
        // while it goes away nothing brings it back
        show.visible = false;
        assert_eq!(pass(17.0, &show, at(90.0)), 0);
    }
    #[test]
    fn when_the_game_can_be_seen() {
        let (one, two) = (1, 2);
        assert!(in_sight(Front::Game, Some(one), 0, false) && in_sight(Front::Glass, Some(one), 0, false));
        assert!(in_sight(Front::Other, Some(one), two, false), "a browser on the other monitor hides nothing");
        assert!(!in_sight(Front::Other, Some(one), one, false) && !in_sight(Front::Nobody, Some(one), 0, false) && !in_sight(Front::Game, None, 0, false));
        // behind a browser, with the chat on the other monitor in front: the overlay would be over the browser
        assert!(!in_sight(Front::Other, Some(one), two, true) && !in_sight(Front::Glass, Some(one), 0, true));
    }
    /// The monitors of the owner: one of them to the left of the main one, and higher.
    #[test]
    fn places_on_two_monitors() {
        let (main, left) = ([0, 0, 2560, 1440], [-1080, -672, 0, 1248]);
        let size = vec2(200.0, 100.0);
        let at = |a, c: &str| spot(a, 1.0, size, c, margin(c, ""));
        assert_eq!([at(main, "tl"), at(main, "br"), at(main, "tc"), at(main, "mr")], [[16, 16], [2344, 1324], [1180, 16], [2344, 670]]);
        assert_eq!([at(left, "tl"), at(left, "tr"), at(left, "bl"), at(left, "ml")], [[-1064, -656], [-216, -656], [-1064, 1132], [-1064, 238]]);
        // a bar hangs from the edge
        assert_eq!(spot(main, 1.0, size, "tc", margin("tc", "notch")), [1180, 0]);
        // at 150 % everything is in points
        assert_eq!(spot([0, 0, 3840, 2160], 1.5, size, "br", margin("br", "")), [3840 - 24 - 300, 2160 - 24 - 150]);
        // values of another screen, and a box bigger than the window of the game: never outside
        assert_eq!(spot(left, 1.0, size, "tl", vec2(5000.0, -300.0)), [-200, -672]);
        assert_eq!(spot([10, 20, 110, 60], 1.0, size, "br", margin("br", "")), [10, 20]);
        for c in layout::CORNERS {
            for a in [main, left] {
                let p = at(a, c);
                assert_eq!(dropped(a, 1.0, size, "", p), (c, margin(c, "")), "dropped where it was: nothing changes");
            }
        }
        // the middle of the screen has no corner of its own: the nearest side
        assert_eq!(dropped(main, 1.0, size, "", [1100, 670]).0, "ml");
        assert_eq!(dropped(left, 1.0, size, "", [-3000, -3000]), ("tl", Vec2::ZERO));
        // near the usual place it goes there; farther it stays where it was left
        assert_eq!((dropped(main, 1.0, size, "", [20, 10]), dropped(main, 1.0, size, "", [60, 80])), (("tl", vec2(16.0, 16.0)), ("tl", vec2(60.0, 80.0))));
    }
}
