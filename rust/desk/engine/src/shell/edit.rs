//! The desktop being edited, on the desktop itself: a layer over each monitor where the widgets come loose, with the gallery,
//! the options of what is chosen and the sections. Nothing here touches Windows: `mod.rs` brings the mouse and the keys, and
//! does what `Did` asks.
//!
//! One list (`scene`) says where every control of a layer is: the drawing, the buttons of the mouse and the keyboard all walk
//! the same one. Widgets, bars and grips are not buttons: they are found by where they are when the button goes down.
use super::{Act, Lang};
use super::feed::News;
use super::kit::{Box4, inside};
use super::view::{Part, View, sample_news};
use crate::win::Monitor;
use desk_model::custom::{self, HIDES, NEEDED};
use desk_model::edit::History;
use desk_model::files::{self, Config};
use desk_model::motion::{self, Spring};
use desk_model::options::{self, Ask, Of};
use desk_model::place::{self, CELL, Grip, Place, held, pulled, snap, within};
use desk_model::sections::{self, When};
use desk_model::shell::{Edge, Kind, WIDE, WIDGETS, Widget, ZOOM};
use desk_model::theme::Theme;
use serde_json::Value;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[path = "edit_parts.rs"]
mod parts;
use parts::Look;

/// What a button of the layer does.
#[derive(Clone, Debug, PartialEq)]
pub enum Tool {
    Done,
    Cancel,
    Discard,
    Keep,
    Undo,
    Redo,
    /// The desktop of before the last edit.
    Back,
    Gallery,
    Sections,
    /// The panel of what is not a widget.
    Desk(Of),
    Tab(Of),
    Close,
    /// The widgets were off: on again.
    ShowWidgets,
    Add(&'static str),
    /// The size of the chosen widget.
    Size(bool),
    /// An option one way or the other. `None`: of the chosen widget.
    Opt(Option<Of>, &'static str, bool),
    /// Opens or shuts the long list of an option.
    List(&'static str),
    Set(Option<Of>, &'static str, &'static str),
    Twin,
    Delete,
    Away,
    Tidy,
    /// An item of a bar or of the dock: surface, group, place in it.
    Chip(String, usize, usize),
    /// Takes that one out.
    Out(String, usize, usize),
    Put(String),
    Line(String),
    Unorder,
    Section(String),
    New,
    Copy,
    Rename,
    Remove,
    Icon(&'static str),
    Programs,
    Program(String),
    Screens,
    Screen(String),
    Hours,
    /// A rule of hours: which, its end or its beginning, later or earlier.
    Hour(usize, bool, bool),
    Unrule(usize),
}
/// What is to be done after something was heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Did {
    #[default]
    Nothing,
    /// The layers are drawn again.
    Paint,
    /// And the bars, the dock and the places too: the choices are others.
    Change,
    /// The end, keeping it.
    Save,
    /// The end, as it was before.
    Leave,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Panel {
    None,
    Gallery,
    Sections,
    Desk(Of),
    /// "Leave without saving?"
    Leave,
}
/// A widget where it is now: on which screen, in pixels of the desktop, and the scale it is drawn with.
#[derive(Clone)]
struct At {
    id: String,
    n: usize,
    index: usize,
    px: Box4,
    scale: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Over {
    Widget(usize, usize),
    Desk(usize, Of),
    Card(&'static str),
}
/// On its way to a new place, in pixels of the desktop.
#[derive(Clone)]
struct Glide {
    id: String,
    now: [Spring; 4],
    to: Box4,
}
#[derive(Clone)]
enum Hand {
    /// A widget (`id`), or a new one out of the gallery (`kind`). `off`: where in it the hand holds.
    Move { id: String, kind: Option<&'static str>, off: [f32; 2], one: [f32; 2], zoom: f32, screen: usize, at: Box4, lines: Vec<Box4> },
    Size { id: String, grip: Grip, screen: usize, from: Box4, at: Box4, unit: f32, zoom: f32, wide: f32, tall: f32, new_zoom: f32, new_wide: f32 },
    Chip { surface: String, group: usize, n: usize, name: String },
}
/// All that the release needs is taken when the button goes down: it may come without news.
#[derive(Clone)]
struct Drag {
    /// The layer where the button went down: the mouse is told from its corner.
    layer: usize,
    down: [f32; 2],
    px: [f32; 2],
    moved: bool,
    hand: Hand,
    /// Places for the ones that had none, so that taking one out does not move the others.
    pins: Vec<(String, Place)>,
    others: Vec<Vec<Box4>>,
    areas: Vec<Box4>,
    units: Vec<f32>,
}
#[derive(Clone)]
pub struct Editor {
    /// The theme with nothing of the person in it, in the tone that was chosen.
    pub bare: Theme,
    /// As it was when it began.
    pub first: Config,
    /// Windows was asked for less movement: everything is at once.
    pub still: bool,
    /// `first` with the sections of the person: what "nothing changed" is compared with.
    base: Config,
    before: Option<Config>,
    exes: Vec<String>,
    history: History<Config>,
    sel: Option<String>,
    panel: Panel,
    /// The screen of the open panel.
    on: usize,
    /// The control the keyboard is on.
    focus: Option<Tool>,
    scroll: f32,
    list: Option<&'static str>,
    /// `Tool::Programs` or `Tool::Screens`: the list that is open under the rules.
    adding: Option<Tool>,
    /// The name being typed.
    name: Option<String>,
    hover: Option<Over>,
    drag: Option<Drag>,
    glide: Vec<Glide>,
    come: Spring,
    /// A line over the desktop until the next thing is done.
    pub(super) say: Option<(&'static str, &'static str)>,
    /// The space that opened the name field comes as a letter after it: not part of the name.
    swallow: bool,
}

const BAR: f32 = 44.0;
const HEAD: f32 = 42.0;
const ROW: f32 = 34.0;
const PANEL: f32 = 320.0;
const GALLERY: f32 = 340.0;
const CARD: f32 = 128.0;
const GRIP: f32 = 9.0;
const RULES: usize = 6;

/// The name as `Place` keeps it: the main one is the main one, whichever it is tomorrow.
fn monitor(m: &Monitor) -> String {
    if m.main { String::new() } else { m.name() }
}
fn over(a: Box4, b: Box4) -> bool {
    place::touch(a, b)
}
fn shift([l, t, r, b]: Box4, x: f32, y: f32) -> Box4 {
    [l + x, t + y, r + x, b + y]
}
/// The eight points of the chosen widget.
fn grips(b: Box4) -> [(Grip, [f32; 2]); 8] {
    let x = [b[0], (b[0] + b[2]) / 2.0, b[2]];
    let y = [b[1], (b[1] + b[3]) / 2.0, b[3]];
    // the corners first: on a small widget they are what is under the mouse
    [[-1, -1], [1, -1], [-1, 1], [1, 1], [0, -1], [0, 1], [-1, 0], [1, 0]].map(|g: Grip| (g, [x[(g[0] + 1) as usize], y[(g[1] + 1) as usize]]))
}

// ------------------------------------------------------------------- what is on the screen
impl View {
    fn e(&self) -> &Editor {
        self.editor.as_ref().expect("only while editing")
    }
    fn ed(&mut self) -> &mut Editor {
        self.editor.as_mut().expect("only while editing")
    }
    fn main_screen(&self) -> usize {
        self.screens.iter().position(|s| s.0.main).unwrap_or(0)
    }
    fn screen_size(&self, n: usize) -> [f32; 2] {
        self.screens.get(n).map_or([0.0; 2], |(m, k)| [(m.at[2] - m.at[0]) as f32 / k, (m.at[3] - m.at[1]) as f32 / k])
    }
    /// Where the layer `n` begins, in the units of its monitor.
    fn origin(&self, n: usize) -> [f32; 2] {
        self.screens.get(n).map_or([0.0; 2], |(m, k)| [m.at[0] as f32 / k, m.at[1] as f32 / k])
    }
    fn room_of(&self, n: usize) -> Box4 {
        let Some((m, k)) = self.screens.get(n) else { return [0.0; 4] };
        let [x, y] = self.origin(n);
        shift(self.area(m, *k), -x, -y)
    }
    fn in_layer(&self, n: usize, px: Box4) -> Box4 {
        let Some((m, k)) = self.screens.get(n) else { return [0.0; 4] };
        [(px[0] - m.at[0] as f32) / k, (px[1] - m.at[1] as f32) / k, (px[2] - m.at[0] as f32) / k, (px[3] - m.at[1] as f32) / k]
    }
    fn widgets_at(&self, news: &News) -> Vec<At> {
        let Some(p) = self.profile() else { return vec![] };
        let mut all = vec![];
        for (n, (m, k)) in self.screens.iter().enumerate() {
            for (part, at, scale) in self.place_all(m, *k, news) {
                if let Part::Widget(i) = part && let Some(w) = p.widgets.get(i) {
                    all.push(At { id: w.id.clone(), n, index: i, px: at.map(|x| x as f32), scale });
                }
            }
        }
        all
    }
    /// The bars, the dock and the hour of a screen, in the units of its layer.
    fn fixed(&self, n: usize, news: &News) -> Vec<(Of, Box4, usize)> {
        let Some((m, k)) = self.screens.get(n) else { return vec![] };
        let surfaces = self.surfaces();
        self.place_all(m, *k, news).into_iter().filter_map(|(part, at, _)| {
            let b = self.in_layer(n, at.map(|x| x as f32));
            match part {
                Part::Bar(i) => Some((Of::Bar, b, i)),
                Part::Dock(i) => {
                    let s = surfaces.get(i)?;
                    let mut d = self.dock_box(s, b[2] - b[0], b[3] - b[1]);
                    // what is seen of it ends a little before the edge of the screen
                    match s.edge {
                        Edge::Left => d[0] += s.float,
                        Edge::Right => d[2] -= s.float,
                        _ => d[3] -= s.float,
                    }
                    Some((Of::Dock, shift(d, b[0], b[1]), i))
                }
                Part::Clock => Some((Of::Ring, b, 0)),
                _ => None,
            }
        }).collect()
    }
    fn section_id(&self) -> String {
        self.profile().map_or_else(String::new, |p| p.id.clone())
    }
    fn section_name(&self, id: &str) -> String {
        let lang = if self.lang == super::Lang::Pt { "pt-BR" } else { "en-US" };
        self.theme.profiles.iter().find(|p| p.id == id).map_or_else(String::new, |p| Theme::said(&p.name, lang).to_string())
    }
    /// The chosen widget, as it is kept.
    fn chosen_widget(&self) -> Option<&Widget> {
        let (e, id) = (self.e(), self.section_id());
        let sel = e.sel.as_ref()?;
        self.config.custom.sections.iter().find(|s| s.id == id)?.widgets.iter().find(|w| w.id == *sel)
    }
    /// Something is another than it was. The set that is seen is no part of it: it is not in the file of the choices.
    pub(super) fn changed(&self) -> bool {
        self.e().history.now != self.e().base
    }
    /// What the size of all widgets is on a screen now: what one that is there was drawn with.
    fn unit(&self, n: usize, all: &[At]) -> f32 {
        let all_of = |a: &At| -> Option<f32> {
            let w = self.profile().and_then(|p| p.widgets.get(a.index))?;
            Some(a.scale / self.screens.get(a.n)?.1 / w.zoom())
        };
        all.iter().find(|a| a.n == n).and_then(all_of).unwrap_or_else(|| self.config.custom.widget_size.clamp(*custom::WIDGET.start(), *custom::WIDGET.end()))
    }
    fn boxes(&self, n: usize, all: &[At], but: &str) -> Vec<Box4> {
        let k = self.screens.get(n).map_or(1.0, |s| s.1);
        all.iter().filter(|a| a.n == n && a.id != but).map(|a| a.px.map(|x| x / k)).collect()
    }
    fn one(&self, w: &Widget, news: &News) -> [f32; 2] {
        [w.wide(), self.tall(w, news)]
    }
    /// Places for the widgets of the section that have none, from where they are now.
    fn pins(&self, news: &News, all: &[At]) -> Vec<(String, Place)> {
        // with the widgets off none of them is seen anywhere: they stay in their columns
        if !self.config.widgets {
            return vec![];
        }
        let id = self.section_id();
        let Some(s) = self.config.custom.sections.iter().find(|s| s.id == id) else { return vec![] };
        let main = self.main_screen();
        let mut taken = self.boxes(main, all, "");
        let mut out = vec![];
        for w in s.widgets.iter().filter(|w| w.place.is_none()) {
            let (n, b) = match all.iter().find(|a| a.id == w.id) {
                Some(a) => {
                    let k = self.screens[a.n].1;
                    (a.n, a.px.map(|x| x / k))
                }
                None => {
                    let Some((m, k)) = self.screens.get(main) else { continue };
                    let f = self.unit(main, all) * w.zoom();
                    let size = self.one(w, news).map(|x| x * f);
                    let b = place::room(size, &taken, self.area(m, *k));
                    taken.push(b);
                    (main, b)
                }
            };
            let (m, k) = &self.screens[n];
            out.push((w.id.clone(), Place::of(b, self.area(m, *k), &monitor(m))));
        }
        out
    }
}

// ------------------------------------------------------------------- what is done
impl View {
    /// The draft is what is on the desktop.
    fn wear_draft(&mut self) {
        let e = self.e();
        let (config, mut theme) = (e.history.now.clone(), e.bare.clone());
        config.custom.theme(&mut theme);
        (self.config, self.theme) = (config, theme);
    }
    /// What changed its place without the hand glides there.
    fn settle(&mut self, was: &[At], news: &News) {
        if self.e().still {
            self.ed().glide.clear();
            return;
        }
        let new = self.widgets_at(news);
        let e = self.ed();
        for a in new {
            let Some(o) = was.iter().find(|o| o.id == a.id) else { continue };
            let on = e.glide.iter().position(|g| g.id == a.id);
            if on.is_none() && o.px == a.px {
                continue;
            }
            let now = on.map_or_else(|| o.px.map(Spring::at), |i| e.glide.remove(i).now);
            e.glide.push(Glide { id: a.id, now, to: a.px });
        }
    }
    /// One step of the history. `kind`: the same one again is the same step.
    fn put_draft(&mut self, kind: &str, f: impl FnOnce(&mut Config)) -> Did {
        let bare = self.e().bare.clone();
        let mut c = self.e().history.now.clone();
        f(&mut c);
        for s in c.custom.own(&bare) {
            sections::name(&mut s.widgets);
        }
        if c == self.e().history.now {
            return Did::Paint;
        }
        self.ed().history.put(c, kind);
        self.wear_draft();
        Did::Change
    }
    fn change(&mut self, kind: &str, news: &News, f: impl FnOnce(&mut Config)) -> Did {
        let was = self.widgets_at(news);
        let did = self.put_draft(kind, f);
        if did == Did::Change {
            self.settle(&was, news);
        }
        did
    }
    /// A change of the widgets of the section, after every one of them has a place.
    fn change_section(&mut self, kind: &str, news: &News, f: impl FnOnce(&mut sections::Section)) -> Did {
        let (id, all) = (self.section_id(), self.widgets_at(news));
        let pins = self.pins(news, &all);
        self.change(kind, news, |c| {
            let Some(s) = sections::find(&mut c.custom.sections, &id) else { return };
            for (w, p) in pins {
                if let Some(w) = s.widget(&w) {
                    w.place = Some(p);
                }
            }
            f(s);
        })
    }
    fn open_panel(&mut self, p: Panel, n: usize) {
        let mut did = false;
        let e = self.ed();
        if e.panel != p || e.on != n {
            (e.panel, e.on, did) = (p, n, true);
        }
        if did {
            let still = e.still;
            (e.scroll, e.list, e.adding, e.focus) = (0.0, None, None, None);
            e.come = Spring::at(if still { 1.0 } else { 0.0 });
            self.keep_name();
        }
    }
    fn select(&mut self, id: Option<String>) {
        let other = self.e().sel != id;
        let n = self.e().on;
        self.open_panel(Panel::None, n);
        let e = self.ed();
        if other {
            let still = e.still;
            (e.sel, e.scroll, e.list, e.focus) = (id, 0.0, None, None);
            e.come = Spring::at(if still { 1.0 } else { 0.0 });
        }
    }
    /// The name that was typed is written.
    fn keep_name(&mut self) -> Did {
        let Some(typed) = self.ed().name.take() else { return Did::Nothing };
        let id = self.section_id();
        if typed == self.section_name(&id) {
            return Did::Paint;
        }
        let name = sections::cut(&typed);
        self.put_draft("", |c| {
            if let Some(s) = sections::find(&mut c.custom.sections, &id) {
                s.name = name;
            }
        })
    }

    /// `before`: the desktop to go back to, when there is one. `exes`: the programs that are open, as `sections::Now` has them.
    pub fn edit_begin(&mut self, bare: Theme, before: Option<Config>, mut exes: Vec<String>, news: &News) {
        let _ = news;
        exes.sort();
        exes.dedup();
        let first = self.config.clone();
        let mut base = first.clone();
        let sections = base.custom.own(&bare);
        if sections.is_empty() {
            sections::add(sections, "", None);
        }
        for s in sections.iter_mut() {
            sections::name(&mut s.widgets);
        }
        let on = self.main_screen();
        self.editor = Some(Editor { bare, first, still: false, base: base.clone(), before, exes, history: History::new(base), sel: None, panel: Panel::None, on, focus: None, scroll: 0.0, list: None, adding: None, name: None, hover: None, drag: None, glide: vec![], come: Spring::at(1.0), say: None, swallow: false });
        self.wear_draft();
    }

    /// The widget that `at` of the layer `n` is on, the one over the others.
    fn widget_under(&self, n: usize, at: [f32; 2], all: &[At]) -> Option<At> {
        all.iter().rev().find(|a| a.n == n && inside(self.in_layer(n, a.px), at)).cloned()
    }
    fn begin_drag(&self, n: usize, down: [f32; 2], hand: Hand, news: &News, all: &[At], but: &str) -> Drag {
        let many = 0..self.screens.len();
        Drag {
            layer: n,
            down,
            px: down,
            moved: false,
            hand,
            pins: self.pins(news, all),
            others: many.clone().map(|i| self.boxes(i, all, but)).collect(),
            areas: many.clone().map(|i| self.area(&self.screens[i].0, self.screens[i].1)).collect(),
            units: many.map(|i| self.unit(i, all)).collect(),
        }
    }

    /// The button went down where no button of the layer is.
    pub fn edit_down(&mut self, n: usize, at: [f32; 2], keys: Keys, news: &News) -> Did {
        let _ = keys;
        let Some(&(m, k)) = self.screens.get(n).filter(|_| self.editor.is_some()) else { return Did::Nothing };
        self.ed().say = None;
        self.ed().history.cut();
        let px = [m.at[0] as f32 + at[0] * k, m.at[1] as f32 + at[1] * k];
        let scene = self.scene(n, news);
        let on_panel = scene.iter().any(|p| matches!(p.look, Look::Strip | Look::Panel(_)) && inside(p.at, at));
        if let Some(p) = scene.iter().find(|p| p.grab && p.seen && inside(p.at, at)) {
            let all = self.widgets_at(news);
            let hand = match &p.tool {
                Some(Tool::Add(kind)) => {
                    let kind: &'static str = kind;
                    let w = Widget::plain(kind);
                    let one = self.one(&w, &sample_news());
                    let f = self.unit(n, &all);
                    Hand::Move { id: String::new(), kind: Some(kind), off: [one[0] * f / 2.0, one[1] * f / 2.0], one, zoom: 1.0, screen: n, at: [0.0; 4], lines: vec![] }
                }
                Some(Tool::Chip(surface, group, i)) => {
                    let name = match &p.look {
                        Look::Chip(s) => s.clone(),
                        _ => String::new(),
                    };
                    Hand::Chip { surface: surface.clone(), group: *group, n: *i, name }
                }
                _ => return Did::Paint,
            };
            let d = self.begin_drag(n, px, hand, news, &all, "");
            self.ed().drag = Some(d);
            return Did::Paint;
        }
        if on_panel {
            // a click beside the name field keeps the name
            return match self.keep_name() {
                Did::Change => Did::Change,
                _ => Did::Paint,
            };
        }
        if self.e().panel == Panel::Leave {
            return Did::Paint;
        }
        let kept = self.keep_name();
        let done = |d: Did| if kept == Did::Change { Did::Change } else { d };
        let all = self.widgets_at(news);
        // the grips of the chosen one stand a little out of it
        if self.e().panel == Panel::None
            && let Some(a) = all.iter().find(|a| a.n == n && Some(&a.id) == self.e().sel.as_ref()).cloned()
            && let Some((grip, _)) = grips(self.in_layer(n, a.px)).into_iter().find(|(_, p)| (p[0] - at[0]).abs() <= GRIP && (p[1] - at[1]).abs() <= GRIP)
            && let Some(w) = self.profile().and_then(|p| p.widgets.get(a.index)).cloned()
        {
            let from = a.px.map(|x| x / k);
            let (zoom, wide) = (w.zoom(), w.wide());
            let unit = a.scale / k / zoom;
            let hand = Hand::Size { id: a.id.clone(), grip, screen: n, from, at: from, unit, zoom, wide, tall: self.tall(&w, news), new_zoom: zoom, new_wide: wide };
            let d = self.begin_drag(n, px, hand, news, &all, &a.id);
            self.ed().drag = Some(d);
            return done(Did::Paint);
        }
        if let Some(a) = self.widget_under(n, at, &all) {
            let Some(w) = self.profile().and_then(|p| p.widgets.get(a.index)).cloned() else { return Did::Paint };
            self.select(Some(a.id.clone()));
            self.ed().focus = None;
            let b = a.px.map(|x| x / k);
            let f = a.scale / k;
            let off = [px[0] / k - b[0], px[1] / k - b[1]];
            let one = [(b[2] - b[0]) / f, (b[3] - b[1]) / f];
            let hand = Hand::Move { id: a.id.clone(), kind: None, off, one, zoom: w.zoom(), screen: n, at: b, lines: vec![] };
            let d = self.begin_drag(n, px, hand, news, &all, &a.id);
            self.ed().drag = Some(d);
            return done(Did::Paint);
        }
        let fixed = self.fixed(n, news);
        if let Some((of, _, _)) = [Of::Bar, Of::Dock, Of::Ring].iter().find_map(|o| fixed.iter().find(|f| f.0 == *o && inside(f.1, at))) {
            let of = *of;
            self.ed().sel = None;
            self.open_panel(Panel::Desk(of), n);
            return done(Did::Paint);
        }
        self.select(None);
        done(Did::Paint)
    }

    /// The mouse moved, with the button held or not.
    pub fn edit_move(&mut self, n: usize, at: [f32; 2], keys: Keys, news: &News) -> Did {
        let Some(&(m, k)) = self.screens.get(n).filter(|_| self.editor.is_some()) else { return Did::Nothing };
        let px = [m.at[0] as f32 + at[0] * k, m.at[1] as f32 + at[1] * k];
        if self.e().drag.is_some() {
            return self.pull(px, keys.alt);
        }
        let scene = self.scene(n, news);
        let hover = if let Some(p) = scene.iter().find(|p| p.seen && matches!(p.look, Look::Card(_)) && inside(p.at, at)) {
            match p.look {
                Look::Card(kind) => Some(Over::Card(kind)),
                _ => None,
            }
        } else if scene.iter().any(|p| matches!(p.look, Look::Strip | Look::Panel(_)) && inside(p.at, at)) {
            None
        } else if let Some(a) = self.widget_under(n, at, &self.widgets_at(news)) {
            Some(Over::Widget(n, a.index))
        } else {
            self.fixed(n, news).iter().find(|f| inside(f.1, at)).map(|f| Over::Desk(n, f.0))
        };
        if hover == self.e().hover {
            return Did::Nothing;
        }
        self.ed().hover = hover;
        Did::Paint
    }
    fn pull(&mut self, px: [f32; 2], free: bool) -> Did {
        let screens = self.screens.clone();
        let Some(d) = &mut self.ed().drag else { return Did::Nothing };
        let Some(&(_, from_k)) = screens.get(d.layer) else { return Did::Nothing };
        if !d.moved && (px[0] - d.down[0]).hypot(px[1] - d.down[1]) < 3.0 * from_k {
            return Did::Nothing;
        }
        (d.moved, d.px) = (true, px);
        let under = screens.iter().position(|(m, _)| px[0] >= m.at[0] as f32 && px[0] < m.at[2] as f32 && px[1] >= m.at[1] as f32 && px[1] < m.at[3] as f32);
        match &mut d.hand {
            Hand::Move { off, one, zoom, screen, at, lines, .. } => {
                // between monitors it stays on the last one it was on
                *screen = under.unwrap_or(*screen);
                let (k, n) = (screens[*screen].1, *screen);
                let f = d.units[n] * *zoom;
                let (x, y) = (px[0] / k - off[0], px[1] / k - off[1]);
                (*at, *lines) = snap([x, y, x + one[0] * f, y + one[1] * f], &d.others[n], d.areas[n], free);
            }
            Hand::Size { grip, screen, from, at, unit, zoom, wide, tall, new_zoom, new_wide, .. } => {
                let (k, area) = (screens[*screen].1, d.areas[*screen]);
                let by = [(px[0] - d.down[0]) / k, (px[1] - d.down[1]) / k];
                let (w, h) = (from[2] - from[0], from[3] - from[1]);
                let [gx, gy] = *grip;
                if gy == 0 {
                    // the sides change the width alone, up to where the monitor ends
                    let most = if gx < 0 { from[2] - area[0] } else { area[2] - from[0] } / (*unit * *zoom);
                    *new_wide = (*wide + by[0] * f32::from(gx) / (*unit * *zoom)).min(most).clamp(*WIDE.start(), *WIDE.end());
                    *at = within(held(*from, [gx, 1], [*new_wide * *unit * *zoom, *tall * *unit * *zoom]), area);
                } else {
                    let corner = [if gx == 0 { 1 } else { gx }, gy];
                    let f = if gx == 0 { 1.0 + by[1] * f32::from(gy) / h.max(1.0) } else { pulled(*from, corner, by) };
                    let room = [if corner[0] < 0 { from[2] - area[0] } else { area[2] - from[0] }, if gy < 0 { from[3] - area[1] } else { area[3] - from[1] }];
                    let most = *zoom * (room[0] / w.max(1.0)).min(room[1] / h.max(1.0));
                    *new_zoom = (*zoom * f).min(most).clamp(*ZOOM.start(), *ZOOM.end());
                    let f = *new_zoom / *zoom;
                    *at = within(held(*from, corner, [w * f, h * f]), area);
                }
            }
            Hand::Chip { .. } => {}
        }
        Did::Paint
    }
    /// The hand let go: what it did is one step.
    fn release(&mut self, d: Drag) -> Did {
        let id = self.section_id();
        let screens = self.screens.clone();
        let placed = |n: usize, at: Box4| Place::of(at, d.areas[n], &monitor(&screens[n].0));
        let pins = d.pins.clone();
        let with = move |c: &mut Config, f: &mut dyn FnMut(&mut sections::Section)| {
            let Some(s) = sections::find(&mut c.custom.sections, &id) else { return };
            for (w, p) in &pins {
                if let Some(w) = s.widget(w) {
                    w.place = Some(p.clone());
                }
            }
            f(s);
        };
        match d.hand.clone() {
            Hand::Move { id: w, kind: None, screen, at, .. } => {
                let p = placed(screen, at);
                self.put_draft("", |c| {
                    with(c, &mut |s| {
                        if let Some(x) = s.widget(&w) {
                            x.place = Some(p.clone());
                        }
                    })
                })
            }
            Hand::Move { kind: Some(kind), screen, at, .. } => {
                let p = placed(screen, at);
                let mut new = None;
                let did = self.put_draft("", |c| {
                    c.widgets = true;
                    with(c, &mut |s| new = s.put(kind, p.clone()))
                });
                match new {
                    Some(n) => self.ed().sel = Some(n),
                    None => self.ed().say = Some(("Chegou ao limite de 24 widgets neste conjunto.", "This set has all 24 widgets it can take.")),
                }
                did
            }
            Hand::Size { id: w, screen, at, new_zoom, new_wide, zoom, wide, .. } => {
                if new_zoom == zoom && new_wide == wide {
                    return Did::Paint;
                }
                let p = placed(screen, at);
                self.put_draft("", |c| {
                    with(c, &mut |s| {
                        if let Some(x) = s.widget(&w) {
                            x.place = Some(p.clone());
                            if new_zoom != zoom {
                                x.scale = new_zoom;
                            }
                            if new_wide != wide {
                                x.size[0] = new_wide.round();
                            }
                        }
                    })
                })
            }
            Hand::Chip { .. } => Did::Paint,
        }
    }
    pub fn edit_up(&mut self, news: &News) -> Did {
        if self.editor.is_none() {
            return Did::Nothing;
        }
        let Some(d) = self.ed().drag.take() else { return Did::Nothing };
        let n = d.layer;
        let tool = match &d.hand {
            Hand::Move { kind: Some(kind), .. } => Some(Tool::Add(*kind)),
            Hand::Chip { surface, group, n, .. } => Some(Tool::Chip(surface.clone(), *group, *n)),
            _ => None,
        };
        if !d.moved {
            // a click and not a drag
            return match tool {
                Some(t) => self.edit_do(n, &t, news),
                None => Did::Paint,
            };
        }
        let at = {
            let (m, k) = self.screens.get(n).map_or(([0; 4], 1.0), |s| (s.0.at, s.1));
            [(d.px[0] - m[0] as f32) / k, (d.px[1] - m[1] as f32) / k]
        };
        match d.hand.clone() {
            Hand::Chip { surface, group, n: i, .. } => {
                let scene = self.scene(n, news);
                let chip = scene.iter().find_map(|p| match &p.tool {
                    Some(Tool::Chip(s, g, j)) if *s == surface && p.seen && inside(p.at, at) => Some((*g, *j + usize::from(at[0] > (p.at[0] + p.at[2]) / 2.0))),
                    _ => None,
                });
                let zone = || scene.iter().find_map(|p| match &p.look {
                    Look::Zone(s, g) if *s == surface && p.seen && inside(p.at, at) => Some((*g, usize::MAX)),
                    _ => None,
                });
                match chip.or_else(zone) {
                    Some(to) => self.move_chip(&surface, (group, i), to),
                    None => Did::Paint,
                }
            }
            Hand::Move { kind: Some(_), screen, .. } if screen == n && self.scene(n, news).iter().any(|p| matches!(p.look, Look::Panel(_)) && inside(p.at, at)) => Did::Paint,
            _ => {
                // from where the hand left it to where it stays
                let was: Vec<At> = match &d.hand {
                    Hand::Move { id, kind: None, screen, at, .. } | Hand::Size { id, screen, at, .. } => {
                        let k = self.screens[*screen].1;
                        vec![At { id: id.clone(), n: *screen, index: 0, px: at.map(|x| x * k), scale: 0.0 }]
                    }
                    _ => vec![],
                };
                let did = self.release(d);
                if did == Did::Change {
                    self.settle(&was, news);
                }
                did
            }
        }
    }
    /// The monitors are others: what was in the hand was told from the ones of before.
    pub fn edit_screens(&mut self) {
        let (main, many) = (self.main_screen(), self.screens.len());
        if let Some(e) = &mut self.editor {
            (e.drag, e.hover) = (None, None);
            e.glide.clear();
            if e.on >= many {
                e.on = main;
            }
        }
    }
    /// Something else took the mouse while the button was held.
    pub fn edit_lost(&mut self) -> Did {
        if self.editor.is_none() {
            return Did::Nothing;
        }
        match self.ed().drag.take() {
            Some(d) if d.moved && !matches!(d.hand, Hand::Chip { .. } | Hand::Move { kind: Some(_), .. }) => self.release(d),
            Some(_) => Did::Paint,
            None => Did::Nothing,
        }
    }
    pub fn edit_wheel(&mut self, n: usize, at: [f32; 2], steps: i32, news: &News) -> Did {
        if self.editor.is_none() || steps == 0 {
            return Did::Nothing;
        }
        let more = self.scene(n, news).iter().find_map(|p| match p.look {
            Look::Panel(more) if inside(p.at, at) => Some(more),
            _ => None,
        });
        let Some(more) = more else { return Did::Nothing };
        let e = self.ed();
        let to = (e.scroll - steps as f32 * 60.0).clamp(0.0, more);
        if to == e.scroll {
            return Did::Nothing;
        }
        e.scroll = to;
        Did::Paint
    }

    // --------------------------------------------------------------- the buttons
    fn move_chip(&mut self, surface: &str, (g, i): (usize, usize), (to_g, to_i): (usize, usize)) -> Did {
        let Some(mut s) = self.surfaces().into_iter().find(|s| s.id == surface) else { return Did::Paint };
        let mut groups = s.groups_mut();
        if to_g >= groups.len() || g >= groups.len() || i >= groups[g].len() {
            return Did::Paint;
        }
        let item = groups[g].remove(i);
        let j = if to_g == g && to_i > i && to_i != usize::MAX { to_i - 1 } else { to_i }.min(groups[to_g].len());
        groups[to_g].insert(j, item);
        drop(groups);
        let did = self.put_draft("", |c| c.custom.order(&s));
        if matches!(self.e().focus, Some(Tool::Chip(..))) {
            self.ed().focus = Some(Tool::Chip(surface.into(), to_g, j));
        }
        did
    }
    fn resize(&mut self, news: &News, zoom: f32, wide: f32) -> Did {
        let Some(id) = self.chosen_widget().map(|w| w.id.clone()) else { return Did::Nothing };
        self.change_section(&format!("size:{id}"), news, |s| {
            if let Some(w) = s.widget(&id) {
                if zoom != 0.0 {
                    w.scale = ((w.zoom() + zoom) * 100.0).round().clamp(*ZOOM.start() * 100.0, *ZOOM.end() * 100.0) / 100.0;
                }
                if wide != 0.0 {
                    w.size[0] = (w.wide() + wide).clamp(*WIDE.start(), *WIDE.end());
                }
            }
        })
    }
    /// A new widget, or the same one again, where there is room on the screen `n`.
    fn add_widget(&mut self, news: &News, n: usize, like: Option<Widget>, kind: &str) -> Did {
        let Some((m, k)) = self.screens.get(n).copied() else { return Did::Nothing };
        let all = self.widgets_at(news);
        let w = like.clone().unwrap_or_else(|| Widget::plain(kind));
        let f = self.unit(n, &all) * w.zoom();
        let size = self.one(&w, &sample_news()).map(|x| x * f);
        let area = self.area(&m, k);
        let p = Place::of(place::room(size, &self.boxes(n, &all, ""), area), area, &monitor(&m));
        let (mut new, id) = (None, self.section_id());
        let pins = self.pins(news, &all);
        let did = self.change("", news, |c| {
            c.widgets = true;
            let Some(s) = sections::find(&mut c.custom.sections, &id) else { return };
            for (w, p) in pins {
                if let Some(w) = s.widget(&w) {
                    w.place = Some(p);
                }
            }
            new = match &like {
                Some(w) => s.twin(&w.id, p),
                None => s.put(kind, p),
            };
        });
        match new {
            Some(id) => self.ed().sel = Some(id),
            None => self.ed().say = Some(("Chegou ao limite de 24 widgets neste conjunto.", "This set has all 24 widgets it can take.")),
        }
        did
    }
    fn delete(&mut self, news: &News) -> Did {
        let Some(id) = self.chosen_widget().map(|w| w.id.clone()) else { return Did::Nothing };
        let did = self.change_section("", news, |s| s.widgets.retain(|w| w.id != id));
        self.ed().sel = None;
        self.ed().focus = None;
        did
    }
    fn go_to_section(&mut self, id: String) -> Did {
        self.keep_name();
        self.memory.profile = id;
        let e = self.ed();
        (e.sel, e.adding, e.hover) = (None, None, None);
        e.glide.clear();
        e.history.cut();
        Did::Change
    }
    fn section_new(&mut self, like: Option<String>) -> Did {
        let number = self.config.custom.sections.len() + 1;
        let name = match &like {
            Some(id) => format!("{} 2", self.section_name(id)),
            None => self.tx("Conjunto {n}", "Set {n}").replace("{n}", &number.to_string()),
        };
        let mut new = None;
        self.put_draft("", |c| new = sections::add(&mut c.custom.sections, &name, like.as_deref()));
        match new {
            Some(id) => self.go_to_section(id),
            None => {
                self.ed().say = Some(("Chegou ao limite de 12 conjuntos.", "There are all 12 sets there can be."));
                Did::Paint
            }
        }
    }
    fn rule(&mut self, w: When) -> Did {
        let id = self.section_id();
        self.ed().adding = None;
        self.put_draft("", |c| {
            if let Some(s) = sections::find(&mut c.custom.sections, &id)
                && s.when.len() < RULES
                && !s.when.contains(&w)
            {
                s.when.push(w);
            }
        })
    }
    fn option_step(&mut self, news: &News, target: Option<Of>, key: &'static str, to: Option<&str>, up: bool) -> Did {
        let (opt, now) = match target {
            None => {
                let Some(w) = self.chosen_widget() else { return Did::Nothing };
                (options::of(w.name()).iter().find(|o| o.key == key), self.value_of(w, key))
            }
            Some(of) => (options::of_desk(of, &self.config).iter().find(|o| o.key == key), options::read(of, key, &self.config, &self.theme.surfaces)),
        };
        let Some(o) = opt else { return Did::Nothing };
        let v = to.map_or_else(|| options::step(o, &now, up), Value::from);
        // the steps of one number are one step back
        let kind = if matches!(o.ask, Ask::Count { .. }) { format!("opt:{:?}:{target:?}:{key}", self.e().sel) } else { String::new() };
        match target {
            None => {
                let (id, w) = (self.section_id(), self.e().sel.clone().unwrap_or_default());
                // an option can make it taller: it stays where it is all the same
                self.change(&kind, news, |c| {
                    if let Some(x) = sections::find(&mut c.custom.sections, &id).and_then(|s| s.widget(&w)) {
                        x.choose(key, v);
                    }
                })
            }
            Some(of) => self.change(&kind, news, |c| options::write(of, key, c, &v)),
        }
    }

    /// A button of the layer was pressed.
    pub fn edit_do(&mut self, n: usize, t: &Tool, news: &News) -> Did {
        if self.editor.is_none() {
            return Did::Nothing;
        }
        self.ed().say = None;
        let kept = if matches!(t, Tool::Rename) { Did::Nothing } else { self.keep_name() };
        let did = self.press(n, t, news);
        // the name that was kept on the way changed the choices too
        if kept == Did::Change && did == Did::Paint { Did::Change } else { did }
    }
    fn press(&mut self, n: usize, t: &Tool, news: &News) -> Did {
        let id = self.section_id();
        match t {
            Tool::Done => Did::Save,
            Tool::Cancel if self.changed() => {
                self.open_panel(Panel::Leave, self.main_screen());
                self.ed().focus = Some(Tool::Keep);
                Did::Paint
            }
            Tool::Cancel | Tool::Discard => Did::Leave,
            Tool::Keep | Tool::Close => {
                let e = self.ed();
                if e.panel == Panel::None {
                    e.sel = None;
                }
                self.open_panel(Panel::None, n);
                self.ed().focus = None;
                Did::Paint
            }
            Tool::Undo | Tool::Redo => {
                let was = self.widgets_at(news);
                let e = self.ed();
                if !(if *t == Tool::Undo { e.history.undo() } else { e.history.redo() }) {
                    return Did::Paint;
                }
                self.wear_draft();
                self.settle(&was, news);
                Did::Change
            }
            Tool::Back => {
                let Some(was) = self.e().before.clone() else { return Did::Paint };
                self.change("", news, |c| *c = files::back(c, &was))
            }
            Tool::Gallery | Tool::Sections | Tool::Desk(_) => {
                let to = match t {
                    Tool::Gallery => Panel::Gallery,
                    Tool::Sections => Panel::Sections,
                    Tool::Desk(of) => Panel::Desk(*of),
                    _ => Panel::None,
                };
                // the same button again shuts it
                let same = self.e().on == n && (self.e().panel == to || matches!((self.e().panel, to), (Panel::Desk(_), Panel::Desk(_))));
                self.open_panel(if same { Panel::None } else { to }, n);
                Did::Paint
            }
            Tool::Tab(of) => {
                self.open_panel(Panel::Desk(*of), n);
                self.ed().focus = Some(t.clone());
                Did::Paint
            }
            Tool::ShowWidgets => self.change("", news, |c| c.widgets = true),
            Tool::Add(kind) => {
                let n = if self.e().panel == Panel::Gallery { self.e().on } else { n };
                self.add_widget(news, n, None, kind)
            }
            Tool::Size(up) => self.resize(news, if *up { 0.1 } else { -0.1 }, 0.0),
            Tool::Opt(target, key, up) => self.option_step(news, *target, *key, None, *up),
            Tool::List(key) => {
                let e = self.ed();
                e.list = if e.list == Some(*key) { None } else { Some(*key) };
                Did::Paint
            }
            Tool::Set(target, key, v) => {
                self.ed().list = None;
                self.ed().focus = Some(Tool::List(*key));
                match self.option_step(news, *target, *key, Some(*v), true) {
                    Did::Nothing => Did::Paint,
                    d => d,
                }
            }
            Tool::Twin => {
                let Some(w) = self.chosen_widget().cloned() else { return Did::Nothing };
                let n = self.widgets_at(news).iter().find(|a| a.id == w.id).map_or(n, |a| a.n);
                let kind = w.name().to_string();
                self.add_widget(news, n, Some(w), &kind)
            }
            Tool::Delete => self.delete(news),
            Tool::Away => {
                let Some(id) = self.chosen_widget().map(|w| w.id.clone()) else { return Did::Nothing };
                let from = self.widgets_at(news).iter().find(|a| a.id == id).map_or(self.main_screen(), |a| a.n);
                let Some((m, _)) = self.screens.get((from + 1) % self.screens.len().max(1)).copied() else { return Did::Nothing };
                self.change_section("", news, |s| {
                    if let Some(p) = s.widget(&id).and_then(|w| w.place.as_mut()) {
                        p.monitor = monitor(&m);
                    }
                })
            }
            Tool::Tidy => self.change("", news, |c| {
                if let Some(s) = sections::find(&mut c.custom.sections, &id) {
                    s.tidy();
                }
            }),
            // only the keyboard stands on a chip: it is moved with the arrows
            Tool::Chip(..) => {
                self.ed().focus = Some(t.clone());
                Did::Paint
            }
            Tool::Out(surface, g, i) => {
                let Some(mut s) = self.surfaces().into_iter().find(|s| s.id == *surface) else { return Did::Paint };
                let Some(what) = s.groups().get(*g).and_then(|l| l.get(*i)).map(|x| x.what.clone()) else { return Did::Paint };
                self.ed().focus = None;
                if what == "separator" {
                    s.groups_mut()[*g].remove(*i);
                    self.put_draft("", |c| c.custom.order(&s))
                } else if HIDES.contains(&what.as_str()) && !NEEDED.contains(&what.as_str()) {
                    self.put_draft("", |c| c.custom.hide.push(what))
                } else {
                    Did::Paint
                }
            }
            Tool::Put(what) => self.put_draft("", |c| c.custom.hide.retain(|h| h != what)),
            Tool::Line(surface) => {
                let Some(mut s) = self.surfaces().into_iter().find(|s| s.id == *surface) else { return Did::Paint };
                if let Some(l) = s.groups_mut().pop() {
                    l.push(desk_model::shell::Item { what: "separator".into() });
                }
                self.put_draft("", |c| c.custom.order(&s))
            }
            Tool::Unorder => {
                let Panel::Desk(of) = self.e().panel else { return Did::Paint };
                let kind = if of == Of::Dock { Kind::Dock } else { Kind::Bar };
                let ids: Vec<String> = self.surfaces().into_iter().filter(|s| s.kind == kind).map(|s| s.id).collect();
                self.put_draft("", |c| ids.iter().for_each(|i| c.custom.unorder(i)))
            }
            Tool::Section(to) => self.go_to_section(to.clone()),
            Tool::New => self.section_new(None),
            Tool::Copy => self.section_new(Some(id)),
            Tool::Rename => {
                let name = self.section_name(&id);
                self.ed().name = Some(name.chars().take(24).collect());
                Did::Paint
            }
            Tool::Remove => {
                let mut gone = false;
                self.put_draft("", |c| gone = sections::remove(&mut c.custom.sections, &id));
                let first = self.config.custom.sections.first().map(|s| s.id.clone());
                match first.filter(|_| gone) {
                    Some(first) => self.go_to_section(first),
                    None => {
                        self.ed().say = Some(("O último conjunto fica.", "The last set stays."));
                        Did::Paint
                    }
                }
            }
            Tool::Icon(icon) => self.put_draft("", |c| {
                if let Some(s) = sections::find(&mut c.custom.sections, &id) {
                    s.icon = (*icon).into();
                }
            }),
            Tool::Programs | Tool::Screens => {
                let e = self.ed();
                e.adding = if e.adding.as_ref() == Some(t) { None } else { Some(t.clone()) };
                Did::Paint
            }
            Tool::Program(exe) => self.rule(When::Program { exe: exe.clone() }),
            Tool::Screen(m) => self.rule(When::Monitor { id: m.clone() }),
            Tool::Hours => self.rule(When::Hours { from: 18 * 60, to: 23 * 60 }),
            Tool::Hour(i, end, up) => self.put_draft(&format!("hour:{id}:{i}:{end}"), |c| {
                if let Some(When::Hours { from, to }) = sections::find(&mut c.custom.sections, &id).and_then(|s| s.when.get_mut(*i)) {
                    let v = if *end { to } else { from };
                    // around midnight; what was written by hand stops at the half hours
                    let half = (i32::from(*v) + if *up { 30 } else { 1410 + 29 }) / 30 * 30;
                    *v = (half % 1440) as u16;
                }
            }),
            Tool::Unrule(i) => self.put_draft("", |c| {
                if let Some(s) = sections::find(&mut c.custom.sections, &id)
                    && *i < s.when.len()
                {
                    s.when.remove(*i);
                }
            }),
        }
    }

    // --------------------------------------------------------------- the keyboard
    /// The layers with controls, in the order the keyboard goes: the toolbar, then the panel.
    fn controls(&self, news: &News) -> Vec<(usize, Tool)> {
        let main = self.main_screen();
        let mut l: Vec<(usize, Tool)> = vec![];
        for n in std::iter::once(main).chain((0..self.screens.len()).filter(|n| *n != main)) {
            l.extend(self.scene(n, news).into_iter().filter_map(|p| p.tool.map(|t| (n, t))));
        }
        l
    }
    /// The ones of the open panel alone.
    fn panel_controls(&self, news: &News) -> Vec<(usize, Tool)> {
        (0..self.screens.len()).flat_map(|n| self.scene(n, news).into_iter().skip_while(|p| !matches!(p.look, Look::Panel(_))).filter_map(move |p| p.tool.map(|t| (n, t)))).collect()
    }
    /// What can be chosen on the desktop itself: widgets, then the ring, the bar and the dock.
    fn choices(&self, news: &News) -> Vec<(Option<String>, Option<Of>, usize)> {
        let all = self.widgets_at(news);
        let mut l: Vec<_> = self.profile().map_or(&[][..], |p| &p.widgets).iter().filter_map(|w| all.iter().find(|a| a.id == w.id)).map(|a| (Some(a.id.clone()), None, a.n)).collect();
        for of in [Of::Ring, Of::Bar, Of::Dock] {
            if let Some(n) = (0..self.screens.len()).find(|n| self.fixed(*n, news).iter().any(|f| f.0 == of)) {
                l.push((None, Some(of), n));
            }
        }
        l
    }
    /// The keyboard is on a control: it is scrolled into sight.
    fn reveal(&mut self, news: &News) {
        let e = self.e();
        let Some(focus) = e.focus.clone() else { return };
        let mut by = 0.0;
        for n in 0..self.screens.len() {
            let scene = self.scene(n, news);
            let Some(panel) = scene.iter().find(|p| matches!(p.look, Look::Panel(_))) else { continue };
            let Some(p) = scene.iter().find(|p| p.tool.as_ref() == Some(&focus) && !p.seen) else { continue };
            let (top, foot) = (panel.at[1] + HEAD, panel.at[3] - 6.0);
            by = if p.at[1] < top { p.at[1] - top } else { p.at[3] - foot };
        }
        let e = self.ed();
        e.scroll = (e.scroll + by).max(0.0);
    }
    fn next(&mut self, back: bool, news: &News) -> Did {
        let e = self.e();
        let around = |i: usize, n: usize| if back { (i + n - 1) % n } else { (i + 1) % n };
        // a gallery, the sections and the question keep the keyboard
        let closed = matches!(e.panel, Panel::Gallery | Panel::Sections | Panel::Leave);
        if closed {
            let l = if e.panel == Panel::Leave { self.controls(news) } else { self.panel_controls(news) };
            if l.is_empty() {
                return Did::Nothing;
            }
            let i = l.iter().position(|c| Some(&c.1) == self.e().focus.as_ref());
            let to = i.map_or(if back { l.len() - 1 } else { 0 }, |i| around(i, l.len()));
            self.ed().focus = Some(l[to].1.clone());
            self.reveal(news);
            return Did::Paint;
        }
        let choices = self.choices(news);
        let controls = self.controls(news);
        if let Some(f) = self.e().focus.clone() {
            let i = controls.iter().position(|c| c.1 == f);
            let to = i.and_then(|i| if back { i.checked_sub(1) } else { Some(i + 1).filter(|i| *i < controls.len()) });
            match to {
                Some(to) => self.ed().focus = Some(controls[to].1.clone()),
                None => {
                    // back to the desktop
                    self.ed().focus = None;
                    let c = if back { choices.last() } else { choices.first() };
                    if let Some(c) = c.cloned() {
                        self.choose(c);
                    }
                }
            }
            self.reveal(news);
            return Did::Paint;
        }
        let e = self.e();
        let now = choices.iter().position(|c| match e.panel {
            Panel::Desk(of) => c.1 == Some(of),
            _ => c.0.is_some() && c.0 == e.sel,
        });
        let to = match now {
            Some(i) => if back { i.checked_sub(1) } else { Some(i + 1).filter(|i| *i < choices.len()) },
            None if choices.is_empty() => None,
            None => Some(if back { choices.len() - 1 } else { 0 }),
        };
        match to {
            Some(i) => self.choose(choices[i].clone()),
            None => self.ed().focus = if back { controls.last() } else { controls.first() }.map(|c| c.1.clone()),
        }
        Did::Paint
    }
    fn choose(&mut self, (id, of, n): (Option<String>, Option<Of>, usize)) {
        match of {
            Some(of) => {
                self.ed().sel = None;
                self.open_panel(Panel::Desk(of), n);
            }
            None => self.select(id),
        }
    }
    fn escape(&mut self, news: &News) -> Did {
        let e = self.ed();
        if e.list.is_some() || e.adding.is_some() {
            (e.list, e.adding, e.focus) = (None, None, None);
        } else if e.panel != Panel::None {
            let n = e.on;
            self.open_panel(Panel::None, n);
        } else if e.focus.is_some() {
            e.focus = None;
        } else if e.sel.is_some() {
            self.select(None);
        } else {
            return self.edit_do(self.main_screen(), &Tool::Cancel, news);
        }
        Did::Paint
    }
    /// An arrow: the focused control changes, or the chosen widget moves.
    fn arrow(&mut self, [x, y]: [i32; 2], keys: Keys, news: &News) -> Did {
        let forward = x + y > 0;
        if let Some(f) = self.e().focus.clone() {
            if y != 0 {
                let l = if matches!(self.e().panel, Panel::Gallery | Panel::Sections) { self.panel_controls(news) } else { self.controls(news) };
                let Some(i) = l.iter().position(|c| c.1 == f) else { return Did::Nothing };
                let to = if forward { (i + 1).min(l.len() - 1) } else { i.saturating_sub(1) };
                self.ed().focus = Some(l[to].1.clone());
                self.reveal(news);
                return Did::Paint;
            }
            let n = self.e().on;
            return match &f {
                Tool::Size(_) => self.edit_do(n, &Tool::Size(forward), news),
                Tool::Opt(t, key, _) => self.edit_do(n, &Tool::Opt(*t, *key, forward), news),
                Tool::Hour(i, end, _) => self.edit_do(n, &Tool::Hour(*i, *end, forward), news),
                Tool::Chip(s, g, i) => {
                    let Some(surface) = self.surfaces().into_iter().find(|x| x.id == *s) else { return Did::Nothing };
                    let lens: Vec<usize> = surface.groups().iter().map(|l| l.len()).collect();
                    // past the end of a group it goes on in the next one
                    let to = match (forward, *i) {
                        (true, i) if i + 1 < lens.get(*g).copied().unwrap_or(0) => (*g, i + 2),
                        (true, _) if g + 1 < lens.len() => (g + 1, 0),
                        (false, i) if i > 0 => (*g, i - 1),
                        (false, _) if *g > 0 => (g - 1, usize::MAX),
                        _ => return Did::Nothing,
                    };
                    self.move_chip(s, (*g, *i), to)
                }
                _ => {
                    let l = self.controls(news);
                    let Some(i) = l.iter().position(|c| c.1 == f) else { return Did::Nothing };
                    let to = if forward { (i + 1).min(l.len() - 1) } else { i.saturating_sub(1) };
                    self.ed().focus = Some(l[to].1.clone());
                    self.reveal(news);
                    Did::Paint
                }
            };
        }
        if keys.ctrl {
            return self.resize(news, -(y as f32) * 0.05, x as f32 * CELL);
        }
        let Some(id) = self.chosen_widget().map(|w| w.id.clone()) else { return Did::Nothing };
        let Some(a) = self.widgets_at(news).into_iter().find(|a| a.id == id) else { return Did::Nothing };
        let (m, k) = self.screens[a.n];
        let step = if keys.shift { 1.0 } else { CELL };
        let area = self.area(&m, k);
        let b = within(place::moved(a.px.map(|v| v / k), [x as f32 * step, y as f32 * step]), area);
        let p = Place::of(b, area, &monitor(&m));
        let did = self.change_section(&format!("arrow:{id}"), news, |s| {
            if let Some(w) = s.widget(&id) {
                w.place = Some(p);
            }
        });
        // an arrow is the hand itself: nothing glides
        self.ed().glide.clear();
        did
    }
    /// `key`: a virtual key of Windows.
    pub fn edit_key(&mut self, key: u16, keys: Keys, news: &News) -> Did {
        if self.editor.is_none() {
            return Did::Nothing;
        }
        let key = VIRTUAL_KEY(key);
        if self.e().drag.is_some() {
            // only the drag is given up
            if key != VK_ESCAPE {
                return Did::Nothing;
            }
            self.ed().drag = None;
            return Did::Paint;
        }
        if self.e().name.is_some() {
            return match key {
                VK_RETURN => self.keep_name(),
                VK_ESCAPE => {
                    self.ed().name = None;
                    Did::Paint
                }
                VK_BACK => {
                    if let Some(n) = &mut self.ed().name {
                        n.pop();
                    }
                    Did::Paint
                }
                _ => Did::Nothing,
            };
        }
        self.ed().say = None;
        let n = self.e().on;
        // the desktop waits behind the question
        if self.e().panel == Panel::Leave && (keys.ctrl || !matches!(key, VK_TAB | VK_ESCAPE | VK_RETURN | VK_SPACE) && self.e().focus.is_none()) {
            return Did::Nothing;
        }
        let over = matches!(self.e().panel, Panel::Leave | Panel::Gallery | Panel::Sections);
        if keys.ctrl {
            let tool = match key.0 {
                0x5A if keys.shift => Tool::Redo,
                0x5A => Tool::Undo,
                0x59 => Tool::Redo,
                0x53 => Tool::Done,
                0x44 => Tool::Twin,
                _ => return match key {
                    VK_LEFT => self.arrow([-1, 0], keys, news),
                    VK_RIGHT => self.arrow([1, 0], keys, news),
                    VK_UP => self.arrow([0, -1], keys, news),
                    VK_DOWN => self.arrow([0, 1], keys, news),
                    _ => Did::Nothing,
                },
            };
            return self.edit_do(n, &tool, news);
        }
        match key {
            VK_TAB => self.next(keys.shift, news),
            VK_ESCAPE => self.escape(news),
            VK_RETURN | VK_SPACE => {
                if let Some(f) = self.e().focus.clone() {
                    let n = self.controls(news).into_iter().find(|c| c.1 == f).map_or(n, |c| c.0);
                    let did = self.edit_do(n, &f, news);
                    self.ed().swallow = key == VK_SPACE && self.e().name.is_some();
                    self.reveal(news);
                    return did;
                }
                // into the panel of what is chosen
                let Some((_, t)) = self.panel_controls(news).into_iter().find(|c| c.1 != Tool::Close) else { return Did::Nothing };
                self.ed().focus = Some(t);
                Did::Paint
            }
            VK_LEFT => self.arrow([-1, 0], keys, news),
            VK_RIGHT => self.arrow([1, 0], keys, news),
            VK_UP => self.arrow([0, -1], keys, news),
            VK_DOWN => self.arrow([0, 1], keys, news),
            VK_ADD | VK_OEM_PLUS | VK_SUBTRACT | VK_OEM_MINUS | VK_DELETE if over => Did::Nothing,
            VIRTUAL_KEY(0x47) if self.e().panel == Panel::Leave => Did::Nothing,
            VK_ADD | VK_OEM_PLUS => self.resize(news, 0.1, 0.0),
            VK_SUBTRACT | VK_OEM_MINUS => self.resize(news, -0.1, 0.0),
            VK_DELETE => match self.e().focus.clone() {
                Some(Tool::Chip(s, g, i)) => self.edit_do(n, &Tool::Out(s, g, i), news),
                _ => self.delete(news),
            },
            VIRTUAL_KEY(0x47) => {
                let main = self.main_screen();
                let did = self.edit_do(main, &Tool::Gallery, news);
                if self.e().panel == Panel::Gallery {
                    self.ed().focus = Some(Tool::Add(WIDGETS[0]));
                }
                did
            }
            _ => Did::Nothing,
        }
    }
    pub fn edit_char(&mut self, c: char) -> Did {
        let Some(e) = &mut self.editor else { return Did::Nothing };
        let opened = std::mem::take(&mut e.swallow) && c == ' ';
        let Some(name) = &mut e.name else { return Did::Nothing };
        if opened || c.is_control() || name.chars().count() >= 24 {
            return Did::Nothing;
        }
        name.push(c);
        Did::Paint
    }
    /// What moves by itself, `dt` seconds later. True: still on its way.
    pub fn edit_step(&mut self, dt: f32) -> bool {
        let Some(e) = &mut self.editor else { return false };
        if e.still {
            e.glide.clear();
            e.come = Spring::at(1.0);
            return false;
        }
        let coming = e.come.step(1.0, motion::SLIDE, dt, 0.01);
        e.glide.retain_mut(|g| {
            let mut on = false;
            for (s, to) in g.now.iter_mut().zip(g.to) {
                on |= s.step(to, motion::SLIDE, dt, 0.5);
            }
            on
        });
        coming || !e.glide.is_empty()
    }
    /// For the pictures: what is open in it (`gallery`, `widget`, `dock`, `sections`…), with nothing of the mouse.
    pub fn edit_show(&mut self, what: &str, news: &News) {
        if self.editor.is_none() {
            return;
        }
        let n = self.main_screen();
        match what {
            "gallery" => self.open_panel(Panel::Gallery, n),
            "sections" => self.open_panel(Panel::Sections, n),
            "bar" => self.open_panel(Panel::Desk(Of::Bar), n),
            "dock" => self.open_panel(Panel::Desk(Of::Dock), n),
            _ => {
                let all = self.widgets_at(news);
                let first = all.iter().find(|a| a.n == n).map(|a| a.id.clone());
                self.select(first);
            }
        }
        self.ed().come = Spring::at(1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::super::view::{self, sample};
    use super::super::kit::Kit;
    use super::*;

    const K: Keys = Keys { ctrl: false, shift: false, alt: false };
    const CTRL: Keys = Keys { ctrl: true, shift: false, alt: false };
    fn screen(at: [i32; 4], main: bool, id: u64) -> Monitor {
        Monitor { at, work: at, main, id }
    }
    fn view(screens: Vec<(Monitor, f32)>) -> (View, News) {
        let theme = Theme::read(include_str!("../../../themes/pokeralho.eclipse/darkhub-theme.json")).unwrap();
        let mut v = sample(Kit::new(&theme).unwrap(), theme.clone(), Config::default(), Lang::Pt);
        v.screens = screens;
        let news = view::sample_news();
        v.edit_begin(theme, None, vec!["code.exe".into(), "notepad.exe".into(), "code.exe".into()], &news);
        v.ed().still = true;
        (v, news)
    }
    fn one_screen() -> (View, News) {
        view(vec![(screen([0, 0, 2560, 1440], true, 1), 1.0)])
    }
    fn widgets(v: &View) -> &[Widget] {
        let id = v.section_id();
        &v.config.custom.sections.iter().find(|s| s.id == id).unwrap().widgets
    }
    fn centre(b: Box4) -> [f32; 2] {
        [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]
    }
    /// The first widget of the main screen, and where it is on its layer.
    fn first(v: &View, news: &News) -> (String, Box4) {
        let a = v.widgets_at(news).into_iter().find(|a| a.n == 0).unwrap();
        (a.id, v.in_layer(0, a.px))
    }
    fn where_is(v: &View, news: &News, id: &str) -> (usize, Box4) {
        let a = v.widgets_at(news).into_iter().find(|a| a.id == id).unwrap();
        (a.n, v.in_layer(a.n, a.px))
    }

    #[test]
    fn a_monitor_that_goes_takes_nothing_with_it() {
        let (mut v, news) = view(vec![(screen([0, 0, 2560, 1440], true, 1), 1.0), (screen([2560, 0, 4480, 1080], false, 2), 1.25)]);
        let base = v.config.clone();
        let a = v.widgets_at(&news).into_iter().next().unwrap();
        let c = [(a.px[0] + a.px[2]) / 2.0, (a.px[1] + a.px[3]) / 2.0];
        v.edit_down(0, c, K, &news);
        v.edit_move(0, [3200.0, 500.0], K, &news);
        v.screens.truncate(1);
        v.edit_screens();
        assert_eq!(v.edit_up(&news), Did::Nothing);
        v.edit_move(0, [3200.0, 500.0], K, &news);
        assert!(v.config == base);
    }
    #[test]
    fn nothing_is_done_behind_the_question() {
        let (mut v, news) = one_screen();
        v.edit_do(0, &Tool::Add("ports"), &news);
        let was = v.config.clone();
        v.edit_do(0, &Tool::Cancel, &news);
        for (k, keys) in [(VK_DELETE.0, K), (VK_ADD.0, K), (0x47, K), (0x5A, CTRL), (0x44, CTRL)] {
            v.edit_key(k, keys, &news);
            assert!(v.config == was && v.e().panel == Panel::Leave, "{k}");
        }
    }
    #[test]
    fn one_added_while_they_are_off_leaves_the_columns() {
        let (mut v, news) = one_screen();
        v.put_draft("", |c| c.widgets = false);
        v.edit_do(0, &Tool::Add("ports"), &news);
        assert!(v.config.widgets);
        assert_eq!(widgets(&v).iter().filter(|w| w.place.is_some()).count(), 1);
    }
    #[test]
    fn a_drag_moves_it_and_is_one_step_back() {
        let (mut v, news) = one_screen();
        let base = v.config.clone();
        let (id, b) = first(&v, &news);
        let c = centre(b);
        v.edit_down(0, c, K, &news);
        // under three points nothing happens
        assert_eq!(v.edit_move(0, [c[0] + 1.0, c[1]], K, &news), Did::Nothing);
        for n in 1..=5 {
            v.edit_move(0, [c[0] + 60.0 * n as f32, c[1] - 80.0 * n as f32], Keys { alt: true, ..K }, &news);
        }
        assert_eq!(v.config, base);
        assert_eq!(v.edit_up(&news), Did::Change);
        let (_, now) = where_is(&v, &news, &id);
        assert!((now[0] - b[0] - 300.0).abs() <= 2.0 && (now[1] - b[1] + 400.0).abs() <= 2.0, "{b:?} {now:?}");
        assert!(widgets(&v).iter().all(|w| w.place.is_some()));
        assert_eq!(v.edit_do(0, &Tool::Undo, &news), Did::Change);
        assert_eq!(v.config, base);
        assert!(!v.e().history.can()[0]);
        assert!(v.edit_do(0, &Tool::Done, &news) == Did::Save && !v.changed());
        // and Esc gives up a drag without a step
        v.edit_down(0, c, K, &news);
        v.edit_move(0, [c[0] + 200.0, c[1]], K, &news);
        assert_eq!(v.edit_key(VK_ESCAPE.0, K, &news), Did::Paint);
        assert_eq!((v.edit_up(&news), &v.config), (Did::Nothing, &base));
    }
    #[test]
    fn a_corner_keeps_the_one_across() {
        let (mut v, news) = one_screen();
        let (id, b) = first(&v, &news);
        v.select(Some(id.clone()));
        // (the first one stands at the foot of the screen: it grows upwards)
        v.edit_down(0, [b[0], b[1]], K, &news);
        v.edit_move(0, [b[0] - (b[2] - b[0]) * 0.5, b[1] - (b[3] - b[1]) * 0.5], K, &news);
        assert_eq!(v.edit_up(&news), Did::Change);
        let (_, now) = where_is(&v, &news, &id);
        let w = widgets(&v).iter().find(|w| w.id == id).unwrap();
        assert!((w.scale - 1.5).abs() < 0.02, "{}", w.scale);
        assert!((now[2] - b[2]).abs() <= 2.0 && (now[3] - b[3]).abs() <= 2.0, "{b:?} {now:?}");
        // a side changes the width alone
        let was = w.wide();
        v.edit_down(0, [now[2], (now[1] + now[3]) / 2.0], K, &news);
        v.edit_move(0, [now[2] + 90.0, (now[1] + now[3]) / 2.0], K, &news);
        v.edit_up(&news);
        let w = widgets(&v).iter().find(|w| w.id == id).unwrap();
        assert!(w.wide() > was && (w.scale - 1.5).abs() < 0.02, "{was} {}", w.wide());
    }
    #[test]
    fn the_keyboard_does_everything() {
        let (mut v, news) = one_screen();
        let base = v.config.clone();
        assert_eq!(v.edit_key(VK_TAB.0, K, &news), Did::Paint);
        let id = v.e().sel.clone().unwrap();
        let (_, b) = where_is(&v, &news, &id);
        // held arrows are one step
        for _ in 0..4 {
            assert_eq!(v.edit_key(VK_DOWN.0, K, &news), Did::Change);
        }
        let (_, now) = where_is(&v, &news, &id);
        assert!((now[1] - b[1] - 4.0 * CELL).abs() <= 2.0, "{b:?} {now:?}");
        v.edit_key(0x5A, CTRL, &news);
        assert_eq!(v.config, base);
        // into its panel, to the size, and the arrows change it
        v.edit_key(VK_RETURN.0, K, &news);
        assert_eq!(v.e().focus, Some(Tool::Size(false)));
        assert_eq!(v.edit_key(VK_RIGHT.0, K, &news), Did::Change);
        assert!(widgets(&v).iter().find(|w| w.id == id).unwrap().zoom() > 1.0);
        // Tab goes through every widget, the ring, the bar, the dock and the controls, and comes back
        v.edit_key(VK_ESCAPE.0, K, &news);
        v.edit_key(VK_ESCAPE.0, K, &news);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..300 {
            v.edit_key(VK_TAB.0, K, &news);
            seen.insert(format!("{:?} {:?} {:?}", v.e().sel, v.e().panel, v.e().focus));
        }
        for want in ["Desk(Ring)", "Desk(Bar)", "Desk(Dock)", "Some(Gallery)", "Some(Sections)", "Some(Done)"] {
            assert!(seen.iter().any(|s| s.contains(want)), "{want}");
        }
        v.edit_key(0x47, K, &news);
        assert_eq!((v.e().panel, v.e().focus.clone()), (Panel::Gallery, Some(Tool::Add("clock"))));
    }
    #[test]
    fn add_twice_and_delete_and_undo_give_back_the_same() {
        let (mut v, news) = one_screen();
        let base = v.config.clone();
        let n = widgets(&v).len();
        assert_eq!(v.edit_do(0, &Tool::Add("gpu"), &news), Did::Change);
        assert_eq!(v.edit_do(0, &Tool::Twin, &news), Did::Change);
        assert_eq!(widgets(&v).len(), n + 2);
        assert_eq!(v.edit_key(VK_DELETE.0, K, &news), Did::Change);
        assert_eq!(widgets(&v).len(), n + 1);
        for _ in 0..3 {
            assert_eq!(v.edit_key(0x5A, CTRL, &news), Did::Change);
        }
        assert_eq!(v.config, base);
        assert!(v.edit_do(0, &Tool::Done, &news) == Did::Save && !v.changed());
        for _ in 0..40 {
            v.edit_do(0, &Tool::Add("ports"), &news);
        }
        assert!(widgets(&v).len() == sections::WIDGETS_MOST && v.e().say.is_some());
    }
    #[test]
    fn sections_and_their_rules() {
        let (mut v, news) = one_screen();
        let n = v.config.custom.sections.len();
        v.edit_do(0, &Tool::Sections, &news);
        assert_eq!(v.edit_do(0, &Tool::New, &news), Did::Change);
        let id = v.section_id();
        assert_eq!(v.config.custom.sections.len(), n + 1);
        v.edit_do(0, &Tool::Rename, &news);
        for _ in 0..40 {
            v.edit_key(VK_BACK.0, K, &news);
        }
        "Aula de noite".chars().for_each(|c| _ = v.edit_char(c));
        assert_eq!(v.edit_key(VK_RETURN.0, K, &news), Did::Change);
        assert_eq!(v.section_name(&id), "Aula de noite");
        for t in [Tool::Hours, Tool::Program("code.exe".into()), Tool::Screen(String::new())] {
            assert_eq!(v.edit_do(0, &t, &news), Did::Change, "{t:?}");
        }
        v.edit_do(0, &Tool::Hour(0, false, false), &news);
        let rules = |v: &View| v.config.custom.sections.iter().find(|s| s.id == id).unwrap().when.clone();
        assert_eq!(rules(&v)[0], When::Hours { from: 17 * 60 + 30, to: 23 * 60 });
        for _ in 0..20 {
            v.edit_do(0, &Tool::Hours, &news);
            v.edit_do(0, &Tool::Hour(3, true, true), &news);
        }
        assert!(rules(&v).len() <= RULES);
        v.edit_do(0, &Tool::Unrule(0), &news);
        assert!(!matches!(rules(&v)[0], When::Hours { from: 1050, .. }));
        assert_eq!(v.edit_do(0, &Tool::Remove, &news), Did::Change);
        assert!(v.config.custom.sections.iter().all(|s| s.id != id));
        assert_eq!(v.e().exes, ["code.exe", "notepad.exe"]);
    }
    #[test]
    fn the_order_never_loses_the_menu_and_the_programs() {
        let (mut v, news) = one_screen();
        v.edit_show("dock", &news);
        let all = |v: &View| v.surfaces().iter().flat_map(|s| s.groups().into_iter().flatten().map(|i| i.what.clone()).collect::<Vec<_>>()).collect::<Vec<_>>();
        for of in [Of::Bar, Of::Dock] {
            v.edit_do(0, &Tool::Tab(of), &news);
            for _ in 0..30 {
                let Some(t) = v.scene(0, &news).into_iter().filter_map(|p| p.tool).find(|t| matches!(t, Tool::Out(..))) else { break };
                let was = v.config.clone();
                v.edit_do(0, &t, &news);
                assert_ne!(v.config, was, "{t:?}");
            }
            let chips: Vec<Tool> = v.scene(0, &news).into_iter().filter_map(|p| p.tool).filter(|t| matches!(t, Tool::Chip(..))).collect();
            for t in chips {
                v.ed().focus = Some(t);
                v.edit_key(VK_RIGHT.0, K, &news);
            }
        }
        assert!(NEEDED.iter().all(|n| all(&v).iter().any(|x| x == n)), "{:?}", all(&v));
        // a chip dragged to another group goes there
        let (mut v, news) = one_screen();
        v.edit_show("bar", &news);
        let scene = v.scene(0, &news);
        let chip = scene.iter().find(|p| p.seen && matches!(p.tool, Some(Tool::Chip(..)))).unwrap();
        let Some(Tool::Chip(s, g, i)) = chip.tool.clone() else { unreachable!() };
        let what = v.surfaces().iter().find(|x| x.id == s).unwrap().groups()[g][i].what.clone();
        let zone = scene.iter().rev().find(|p| p.seen && matches!(&p.look, Look::Zone(z, to) if *z == s && *to != g)).unwrap();
        let (from, to, Look::Zone(_, to_g)) = (centre(chip.at), [zone.at[2] - 2.0, zone.at[1] + 2.0], &zone.look) else { unreachable!() };
        v.edit_down(0, from, K, &news);
        v.edit_move(0, to, K, &news);
        assert_eq!(v.edit_up(&news), Did::Change);
        assert_eq!(v.surfaces().iter().find(|x| x.id == s).unwrap().groups()[*to_g].last().unwrap().what, what);
    }
    #[test]
    fn panels_are_inside_and_over_nothing_of_their_own() {
        let many = [([2560, 1440], 1.0), ([1280, 720], 1.25), ([1280, 720], 2.0), ([1366, 768], 1.0), ([1080, 1920], 1.25), ([1080, 1920], 2.0), ([3440, 1440], 1.0)];
        for ([w, h], k) in many {
            let (mut v, news) = view(vec![(screen([0, 0, w, h], true, 1), k)]);
            let size = [w as f32 / k, h as f32 / k];
            let c = v.kit.g.canvas([8, 8]).unwrap();
            for what in ["widget", "gallery", "sections", "bar", "dock", "leave"] {
                v.edit_show(what, &news);
                if what == "leave" {
                    v.open_panel(Panel::Leave, 0);
                }
                let mut hits = vec![];
                v.kit.on(&c, k, true, |_| hits = v.paint(&Part::Edit(0), size, &news, &[])).unwrap();
                assert!(!hits.is_empty(), "{what}");
                for (i, a) in hits.iter().enumerate() {
                    assert!(a.at[0] >= -0.6 && a.at[1] >= -0.6 && a.at[2] <= size[0] + 0.6 && a.at[3] <= size[1] + 0.6, "{what} {size:?} {:?} {:?}", a.act, a.at);
                    assert!(hits[i + 1..].iter().all(|b| a.at[2] <= b.at[0] + 0.6 || a.at[0] >= b.at[2] - 0.6 || a.at[3] <= b.at[1] + 0.6 || a.at[1] >= b.at[3] - 0.6), "{what} {size:?} {:?} {:?} is under another", a.act, a.at);
                }
            }
        }
    }
    #[test]
    fn every_button_does_something() {
        let (mut v, news) = view(vec![(screen([0, 0, 2560, 1440], true, 1), 1.0), (screen([2560, 0, 4480, 1080], false, 2), 1.0)]);
        v.edit_do(0, &Tool::Add("library"), &news);
        let library = v.e().sel.clone();
        for what in ["widget", "gallery", "sections", "bar", "dock"] {
            v.edit_show(what, &news);
            if what == "widget" {
                v.select(library.clone());
            }
            let keep = (v.editor.clone(), v.config.clone(), v.theme.clone(), v.memory.profile.clone());
            let tools: Vec<(usize, Tool)> = v.controls(&news);
            assert!(tools.len() > 5, "{what}");
            for (n, t) in tools {
                assert_ne!(v.edit_do(n, &t, &news), Did::Nothing, "{what} {t:?}");
                (v.editor, v.config, v.theme, v.memory.profile) = keep.clone();
            }
        }
    }
    #[test]
    fn going_back_to_the_previous_can_be_undone() {
        let (mut v, news) = one_screen();
        let mut before = v.config.clone();
        before.custom.bar_size = 1.3;
        v.ed().before = Some(before);
        let was = v.config.clone();
        assert_eq!(v.edit_do(0, &Tool::Back, &news), Did::Change);
        assert_eq!(v.config.custom.bar_size, 1.3);
        v.edit_do(0, &Tool::Undo, &news);
        assert_eq!(v.config, was);
        // leaving with a change asks first
        v.edit_do(0, &Tool::Redo, &news);
        assert_eq!(v.edit_do(0, &Tool::Cancel, &news), Did::Paint);
        assert_eq!(v.e().panel, Panel::Leave);
        assert_eq!(v.edit_do(0, &Tool::Discard, &news), Did::Leave);
        assert_eq!(v.edit_do(0, &Tool::Done, &news), Did::Save);
    }
    #[test]
    fn a_drag_to_another_monitor_lands_there() {
        let (mut v, news) = view(vec![(screen([0, 0, 2560, 1440], true, 1), 1.0), (screen([2560, 0, 5440, 1620], false, 2), 1.5)]);
        let (id, b) = first(&v, &news);
        let c = centre(b);
        v.edit_down(0, c, K, &news);
        // told from the corner of the first monitor, and far outside it: 600, 300 units into the second
        let to = [2560.0 + 600.0 * 1.5, 300.0 * 1.5];
        v.edit_move(0, to, Keys { alt: true, ..K }, &news);
        assert_eq!(v.edit_up(&news), Did::Change);
        let (n, now) = where_is(&v, &news, &id);
        let p = widgets(&v).iter().find(|w| w.id == id).unwrap().place.clone().unwrap();
        assert_eq!((n, p.monitor), (1, v.screens[1].0.name()));
        assert!((centre(now)[0] - 600.0).abs() <= 3.0 && (centre(now)[1] - 300.0).abs() <= 3.0, "{now:?}");
        assert_eq!(v.edit_do(1, &Tool::Away, &news), Did::Change);
        assert_eq!(where_is(&v, &news, &id).0, 0);
    }
}
