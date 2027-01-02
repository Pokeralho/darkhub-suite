//! What the bars, the dock and the widgets look like now. Nothing here opens a window or asks Windows for anything: the
//! same code draws the desktop and the picture of it that a test compares.
use super::apps::{Memory, Pin, Win};
use super::desktop::{self, Do, Entry};
use super::feed::{self, News, Press};
use super::kit::{Box4, Face, Hit, Ink, Kit, Lit, Node, Side};
use super::start::{self, App, Found, Typed};
use super::tray::Icon;
use super::{Act, Lang, With, tx};
use crate::win::Monitor;
use desk_model::custom::{self, Clock};
use desk_model::files::Config;
use desk_model::games::{Games, Size};
use desk_model::options;
use desk_model::place;
use desk_model::shell::{Edge, Kind, Layout, On, Profile, Surface, Widget, fill, grow, sung};
use desk_model::theme::Theme;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Bar(usize),
    Dock(usize),
    /// One of the profile, by its place there.
    Widget(usize),
    Clock,
    Words,
    Pop,
    /// A menu that opens out of a line of another one.
    Sub(usize),
    /// The name of what is under the mouse.
    Tip,
    /// Our Alt+Tab.
    Switch,
    /// The layer of `View::screens[n]` while the desktop is edited.
    Edit(usize),
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tile {
    pub key: String,
    pub name: String,
    pub target: String,
    pub exe: String,
    pub open: Vec<(isize, String)>,
    pub pinned: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Launcher,
    App(usize),
    /// The programs that have no place on a narrow monitor.
    More,
    Bin,
    Line,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pc {
    /// There is something to hear it with.
    pub sound: bool,
    pub volume: f32,
    pub mute: bool,
    /// 0 without network, 1 by cable, 2 by air.
    pub net: u8,
    pub battery: Option<(f32, bool)>,
    pub bin: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    pub year: u16,
    pub month: u16,
    pub week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
}
/// The dock under the mouse: how far it woke up, where the mouse is along it (`x`: also down a dock at a side), how far it
/// went away.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wave {
    pub up: f32,
    pub x: f32,
    pub away: f32,
}
/// A line of a menu. Without a text it is what is between two groups.
#[derive(Clone, Debug, Default)]
pub struct Item {
    pub icon: &'static str,
    /// The drawing of its own program, among the pictures.
    pub face: Option<String>,
    pub text: String,
    /// The keys that do the same.
    pub hint: &'static str,
    /// None: it cannot be done now.
    pub act: Option<Act>,
}
impl From<(&'static str, String, Act)> for Item {
    fn from((icon, text, act): (&'static str, String, Act)) -> Self {
        Self { icon, text, act: Some(act), ..Default::default() }
    }
}
/// What the menu of the desktop needs to know.
#[derive(Default)]
pub struct Desk {
    pub look: desktop::Look,
    /// The icons are seen.
    pub shown: bool,
    /// What Windows makes new and what programs add; none while it does not come.
    pub theirs: Option<(Vec<Entry>, Vec<Entry>)>,
    /// What DarkHub has working in the background.
    pub hub: Vec<String>,
}
/// A game of the menu: its name in the library, the one a person reads and its cover.
#[derive(Clone, Debug, Default)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub face: String,
}
/// The limits of frames of the menu.
pub const LIMITS: [u32; 6] = [60, 90, 120, 141, 165, 240];
pub enum Pop {
    Menu(Vec<Item>),
    /// Our Start menu.
    Start,
    Tray,
    /// The windows of a program: how many small pictures side by side; 0: only their names, when the pictures do not fit.
    Windows(Vec<(isize, String)>, usize),
}
impl Pop {
    pub fn windows(l: Vec<(isize, String)>, [w, h]: [f32; 2]) -> Self {
        let across = (((w - 8.0) / CELL[0]) as usize).clamp(1, 6).min(l.len().max(1));
        let lines = l.len().div_ceil(across);
        let fits = lines <= 2 && lines as f32 * CELL[1] + 8.0 <= h;
        Self::Windows(l, if fits { across } else { 0 })
    }
}
pub struct View {
    pub kit: Kit,
    pub theme: Theme,
    pub config: Config,
    pub lang: Lang,
    pub memory: Memory,
    pub tiles: Vec<Tile>,
    pub front: Option<Win>,
    pub pc: Pc,
    pub time: Time,
    /// Of the minute, for the clocks that show it (`ticks`).
    pub second: u16,
    /// The hour in another time zone: `zone::there` on the screen, made up in the pictures.
    pub zone: fn(&str) -> Option<Time>,
    pub clips: Vec<String>,
    pub names: HashMap<String, String>,
    /// The ones whose target Windows does not know (`Face.lost`).
    pub lost: std::collections::HashSet<String>,
    /// The windows that call the person, until they are seen.
    pub calls: std::collections::HashSet<isize>,
    pub wave: Wave,
    pub pop: Option<Pop>,
    pub switch: Option<super::switch::Switch>,
    /// The menus that are open out of it, by their names (`kids`).
    pub subs: Vec<String>,
    pub desk: Desk,
    /// For the menus: the last games, with their covers among the pictures, and the projects.
    pub games: Vec<Choice>,
    /// Name and folder.
    pub repos: Vec<(String, String)>,
    pub icons: Vec<Icon>,
    pub tip: String,
    /// What the icons of the desktop take on the left, when they stay.
    pub aside: f32,
    pub apps: Vec<App>,
    pub typed: Typed,
    /// Who is signed in.
    pub user: String,
    /// Every monitor and its scale: a widget goes to the one it was put on.
    pub screens: Vec<(Monitor, f32)>,
    /// The desktop is being edited: `config` and `theme` are of the draft.
    pub editor: Option<super::edit::Editor>,
}
impl View {
    /// The picture of a game among the pictures: its cover, or its icon while there is no cover to show.
    pub fn game_face(&self, g: &feed::Game) -> String {
        let [cover, icon] = g.keys();
        let open = self.kit.pictures.borrow();
        if open.contains_key(&cover) || !open.contains_key(&icon) { cover } else { icon }
    }
    /// The choice of the first widget of games of the set in use, with how many that makes.
    pub fn games_choice(&self) -> Games {
        self.games_wanted().into_iter().next().unwrap_or_else(|| self.config.custom.games_of(&Widget::plain("library")))
    }
    /// What each widget of games in use shows, for who reads the library. The gallery of the editor shows one with nothing
    /// chosen.
    pub fn games_wanted(&self) -> Vec<Games> {
        let mut l: Vec<Games> = self.profile().into_iter().flat_map(|p| &p.widgets).filter(|w| w.name() == "library").map(|w| self.config.custom.games_of(w)).collect();
        if self.editor.is_some() {
            l.push(self.config.custom.games_of(&Widget::plain("library")));
        }
        l
    }
    /// This widget changes every second.
    pub fn ticks(&self, w: &Widget) -> bool {
        w.name() == "clock" && (w.on("seconds") || w.on("ring"))
    }
}
/// How many games go in a line of their widget, and how tall the picture of each one is.
fn tiles(s: Size) -> (usize, f32) {
    match s {
        Size::Small => (5, 56.0),
        Size::Medium => (4, 92.0),
        Size::Large => (3, 128.0),
    }
}
/// The name of a program in one line, or in two when it does not fit: cut between words, the most that goes in the first.
fn two(name: &str, fits: impl Fn(&str) -> bool) -> Vec<String> {
    if fits(name) {
        return vec![name.into()];
    }
    let cut = name.match_indices(' ').map(|(n, _)| n).take_while(|n| fits(&name[..*n])).last();
    cut.map_or_else(|| vec![name.into()], |n| vec![name[..n].into(), name[n + 1..].into()])
}
/// Of the Start menu with nothing chosen: 6 programs in a line and 4 lines (`View::start_size`).
pub const START: [f32; 2] = [640.0, 540.0];
/// The least it needs to show something under the search and over its foot.
pub const LEAST: f32 = 264.0;
/// The buttons at its foot: the last ones that can be chosen.
pub const FOOT: usize = 6;
/// Each program of the first page of the Start menu: how much wider and taller the menu is for one more.
const TILE: f32 = 88.0;
const ACROSS: f32 = 96.0;
const LINE: f32 = 42.0;
/// Space around the dock where icons that grow and their names are drawn.
pub const OVER: f32 = 58.0;
/// The same inside of a dock at a side, where the names stand beside the icons and need more.
pub const NAMES: f32 = 170.0;
const SIDE: f32 = 70.0;
/// No icon of a dock is smaller than this to make room for others.
const SMALL: f32 = 24.0;
pub const THUMB: [f32; 2] = [214.0, 134.0];
/// A small picture with its title and the space to the next one.
const CELL: [f32; 2] = [THUMB[0] + 20.0, THUMB[1] + 45.0];
/// Where the small picture `n` is inside its panel.
pub fn thumb(n: usize, across: usize) -> [f32; 2] {
    [14.0 + (n % across) as f32 * CELL[0], 39.0 + (n / across) as f32 * CELL[1]]
}

/// A box of a dock: `along` it, and from its edge of the screen `deep` into it. `size`: of the window of the dock.
fn turned(edge: Edge, [w, h]: [f32; 2], [a, b]: [f32; 2], [near, far]: [f32; 2]) -> Box4 {
    match edge {
        Edge::Left => [near, a, far, b],
        Edge::Right => [w - far, a, w - near, b],
        _ => [a, h - far, b, h - near],
    }
}
/// `15:05` or `3:05 PM`, with the seconds when they are asked for.
fn hour_of(t: Time, half: bool, second: Option<u16>) -> String {
    let second = second.map_or(String::new(), |s| format!(":{:02}", s.min(59)));
    if half { format!("{}:{:02}{second} {}", (t.hour + 11) % 12 + 1, t.minute, if t.hour < 12 { "AM" } else { "PM" }) } else { format!("{:02}:{:02}{second}", t.hour, t.minute) }
}
pub(super) fn text<A>(s: impl Into<String>, f: Face, size: f32, i: Ink) -> Node<A> {
    Node::Text(s.into(), f, size, i, Side::Start)
}
pub(super) fn pad<A>(p: [f32; 4], n: Node<A>) -> Node<A> {
    Node::Pad(p, Box::new(n))
}
pub(super) fn grown<A>(n: Node<A>) -> Node<A> {
    Node::Grow(Box::new(n))
}
/// Of the three groups of a bar: how much is missing for them to be side by side. Nothing or less: they fit.
fn lack(w: f32, [a, b, c]: [f32; 3]) -> f32 {
    20.0 + a + c + if b > 0.0 { b + 40.0 } else { 20.0 } - w
}
/// Where the middle one begins: in the middle, or as near to it as the others let it.
fn middle(w: f32, [a, b, c]: [f32; 3]) -> f32 {
    ((w - b) / 2.0).min(w - 10.0 - c - 20.0 - b).max(10.0 + a + if a > 0.0 { 20.0 } else { 0.0 })
}
/// At most `max` letters, with a sign that there were more.
fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.into() } else { s.chars().take(max - 1).collect::<String>().trim_end().to_string() + "…" }
}
pub(super) fn button(act: Act, tip: &str, on: bool, kid: Node<Act>) -> Node<Act> {
    Node::Button { act, tip: tip.into(), on, round: 7.0, kid: Box::new(kid) }
}

impl View {
    pub fn tx(&self, pt: &'static str, en: &'static str) -> &'static str {
        tx(self.lang, pt, en)
    }
    pub fn surfaces(&self) -> Vec<Surface> {
        self.config.custom.surfaces(self.config.bars, &self.theme.surfaces)
    }
    pub fn profile(&self) -> Option<&Profile> {
        self.theme.profiles.iter().find(|p| p.id == self.memory.profile).or(self.theme.profiles.first())
    }
    pub fn name(&self, key: &str, or: &str) -> String {
        if matches!(key, "explorer" | "microsoft.windows.explorer") || key.ends_with(r"\explorer.exe") || key.ends_with(r"\darkhubfiles.exe") {
            return self.tx("Explorador de Arquivos", "File Explorer").into(); // the file only calls itself Windows Explorer
        }
        if key.ends_with(r"\windowsterminal.exe") {
            return "Terminal".into();
        }
        self.names.get(key).cloned().unwrap_or_else(|| or.into())
    }
    pub fn tile(&self, key: &str) -> Option<&Tile> {
        self.tiles.iter().find(|t| t.key == key)
    }
    /// What can be done with a program of the dock. The lines have its name and not its place: while the menu is open other
    /// programs open and close, and the places change.
    pub fn app_items(&self, t: &Tile) -> Vec<Item> {
        let n = || t.key.clone();
        let low = t.exe.to_lowercase();
        let i = |icon, pt, en, act| Item::from((icon, self.tx(pt, en).to_string(), act));
        let mut l = vec![if t.open.is_empty() { i("ExternalLink", "Abrir", "Open", Act::Again(n())) } else { i("Plus", "Abrir outra janela", "Open another window", Act::Again(n())) }];
        let folders = ["\\explorer.exe", "\\darkhubfiles.exe"].iter().any(|e| low.ends_with(e)) || low == "explorer.exe";
        if low.ends_with(".exe") && !folders {
            // DarkHub itself always is
            if !low.ends_with("\\darkhub.exe") {
                l.push(i("Shield", "Abrir como administrador", "Open as administrator", Act::Raise(n())));
            }
            // nobody opens the folder of the ones of the Store
            if low.contains('\\') && !low.contains("\\windowsapps\\") && !low.contains("\\systemapps\\") {
                l.push(i("FolderOpen", "Abrir o local do arquivo", "Open the file location", Act::Where(n())));
            }
        }
        l.push(Item::default());
        l.push(if t.pinned { i("Pin", "Tirar da dock", "Take off the dock", Act::Pin(n())) } else { i("Pin", "Manter na dock", "Keep on the dock", Act::Pin(n())) });
        if !t.open.is_empty() {
            l.push(Item::default());
            l.push(i("Minus", "Minimizar", "Minimize", Act::Down(n())));
            l.push(match t.open.len() {
                1 => i("X", "Fechar a janela", "Close the window", Act::ShutAll(n())),
                all => Item::from(("X", self.tx("Fechar as {n} janelas", "Close the {n} windows").replace("{n}", &all.to_string()), Act::ShutAll(n()))),
            });
            // ending the one of Windows would take the desktop along
            if !low.ends_with("explorer.exe") {
                l.push(i("XCircle", "Finalizar tarefa", "End task", Act::End(n())));
            }
        }
        l
    }
    /// The pins in their order, and after them what is open and has none.
    pub fn make_tiles(&mut self, open: &[Win]) {
        let mut l: Vec<Tile> = self.memory.pins.iter().flatten().map(|p: &Pin| Tile { key: p.key.clone(), target: p.target.clone(), exe: p.exe.clone(), pinned: true, open: open.iter().filter(|w| p.is(w)).map(|w| (w.h, w.title.clone())).collect(), ..Default::default() }).collect();
        // in the order they were opened, not in the one of the windows, which changes all the time
        let mut rest: Vec<Tile> = vec![];
        for w in open.iter().filter(|w| !self.memory.pins.iter().flatten().any(|p| p.is(w))) {
            match rest.iter_mut().find(|t| t.key == w.key) {
                Some(t) => t.open.push((w.h, w.title.clone())),
                None => rest.push(Tile { key: w.key.clone(), target: if w.key.contains('\\') || w.key.is_empty() { w.exe.clone() } else { format!("shell:AppsFolder\\{}", w.key) }, exe: w.exe.clone(), open: vec![(w.h, w.title.clone())], ..Default::default() }),
            }
        }
        let was = |t: &Tile| self.tiles.iter().position(|o| !o.pinned && o.key == t.key).unwrap_or(usize::MAX);
        rest.sort_by_key(was);
        l.extend(rest);
        for t in &mut l {
            t.open.sort_by_key(|w| w.0);
            if self.lost.contains(&t.key) {
                t.target = t.exe.clone();
            }
            t.name = self.name(&t.key, t.exe.rsplit('\\').next().unwrap_or_default().trim_end_matches(".exe"));
        }
        self.tiles = l;
    }
    pub fn spots(&self, s: &Surface) -> Vec<Spot> {
        let mut l = vec![];
        for i in &s.items {
            match i.what.as_str() {
                "launcher" => l.push(Spot::Launcher),
                "recycle-bin" => l.push(Spot::Bin),
                "separator" if !matches!(l.last(), None | Some(Spot::Line)) => l.push(Spot::Line),
                "pinned" => l.extend(self.tiles.iter().enumerate().filter(|t| t.1.pinned).map(|t| Spot::App(t.0))),
                "running" => l.extend(self.tiles.iter().enumerate().filter(|t| !t.1.pinned).map(|t| Spot::App(t.0))),
                _ => {}
            }
        }
        l
    }
    /// The spots of a dock and the size of its icons, smaller when they do not all fit in `long`, its width or, at a side,
    /// its height. When not even so, the last programs wait behind one more button: they are the third.
    fn fit(&self, s: &Surface, long: f32) -> (Vec<Spot>, f32, Vec<usize>) {
        let (mut l, mut out) = (self.spots(s), vec![]);
        loop {
            let lines = l.iter().filter(|x| **x == Spot::Line).count() as f32;
            let icon = (long - 2.0 * SIDE - 24.0 - lines * 15.0) / (l.len() as f32 - lines).max(1.0) - 8.0;
            let last = l.iter().rposition(|x| matches!(x, Spot::App(_)));
            // the window of the dock is in whole pixels: half of one is not a program less
            let Some(n) = last.filter(|_| icon < SMALL.min(s.icon) - 0.5) else { return (l, icon.clamp(8.0, s.icon), out) };
            if let Spot::App(app) = l.remove(n) {
                out.insert(0, app);
            }
            if out.len() == 1 {
                l.insert(n, Spot::More);
            }
        }
    }
    /// Left and width of each spot of a dock at rest, from the left of its panel, and the width of it.
    fn rest(spots: &[Spot], icon: f32) -> (Vec<(f32, f32)>, f32) {
        let mut x = 12.0;
        let l = spots.iter().map(|p| {
            let w = if *p == Spot::Line { 7.0 } else { icon };
            let at = x;
            x += w + 8.0;
            (at, w)
        }).collect();
        (l, x - 8.0 + 12.0)
    }
    /// The height of a dock with the space to the edge.
    pub fn dock_tall(&self, s: &Surface) -> f32 {
        s.icon + 22.0 + s.float
    }

    /// The windows of a monitor. While the desktop is edited a layer over all of it draws the widgets.
    pub fn place(&self, m: &Monitor, k: f32, news: &News) -> Vec<(Part, [i32; 4], f32)> {
        let mut all = self.place_all(m, k, news);
        if self.editor.is_some() && let Some(n) = self.screens.iter().position(|s| s.0.at == m.at) {
            all.retain(|p| matches!(p.0, Part::Bar(_) | Part::Dock(_)));
            all.push((Part::Edit(n), m.at, k));
        }
        all
    }
    /// Everything on a monitor, in pixels of the desktop.
    /// Each one with its scale: the widgets have a size of their own.
    pub fn place_all(&self, m: &Monitor, k: f32, news: &News) -> Vec<(Part, [i32; 4], f32)> {
        let area = self.area(m, k);
        let widest = self.profile().map_or(0.0, |p| p.widgets.iter().filter(|w| w.place.is_none()).map(|w| w.wide() * w.zoom()).fold(0.0, f32::max));
        // the size that was chosen, or what a narrow monitor has room for
        let mut u = self.size_chosen().min((area[2] - area[0] - 56.0) / widest.max(1.0)).max(0.1);
        let mut best = self.place_at(m, k, news, u);
        let mut out = self.out(m, &best, news).len();
        // a low one has room for all of them in a smaller size
        while out > 0 && u > *custom::WIDGET.start() {
            u = (u - 0.1).max(*custom::WIDGET.start());
            let next = self.place_at(m, k, news, u);
            let left = self.out(m, &next, news).len();
            if left < out {
                (best, out) = (next, left);
            }
        }
        best
    }
    /// The widgets that have no place on the main monitor, by their names.
    pub fn out(&self, m: &Monitor, all: &[(Part, [i32; 4], f32)], news: &News) -> Vec<String> {
        let l = self.profile().filter(|_| m.main && self.config.widgets).map_or(&[][..], |p| &p.widgets);
        l.iter().enumerate().filter(|(n, w)| w.place.is_none() && !self.unheard(w, news) && !all.iter().any(|x| x.0 == Part::Widget(*n))).map(|(_, w)| w.name().to_string()).collect()
    }
    fn size_chosen(&self) -> f32 {
        let u = self.config.custom.widget_size;
        if u.is_finite() { u.clamp(*custom::WIDGET.start(), *custom::WIDGET.end()) } else { 1.0 }
    }
    /// Nothing playing is nothing to show, unless it is being edited.
    fn unheard(&self, w: &Widget, news: &News) -> bool {
        player(w) && news.song.is_none() && self.editor.is_none()
    }
    /// A widget with a place of its own goes to this monitor: the one it names, or the main one when that one is not there.
    fn here(&self, w: &Widget, m: &Monitor) -> bool {
        w.place.as_ref().is_some_and(|p| match self.screens.iter().find(|s| !p.monitor.is_empty() && s.0.name() == p.monitor) {
            Some(s) => s.0.at == m.at,
            None => m.main,
        })
    }
    /// The monitor without bars and docks, in units of 1/96 inch of the whole desktop.
    pub(super) fn area(&self, m: &Monitor, k: f32) -> Box4 {
        self.edges(m, k).1
    }
    /// The windows of the bars and of the docks of a monitor, and what they leave free.
    fn edges(&self, m: &Monitor, k: f32) -> (Vec<(Part, Box4)>, Box4) {
        let [l, t, r, b] = m.at.map(|x| x as f32 / k);
        let [mut left, mut top, mut right, mut bottom] = [l, t, r, b];
        let mut all = vec![];
        let surfaces = self.surfaces();
        let mut on: Vec<(usize, &Surface)> = surfaces.iter().enumerate().filter(|s| s.1.monitors == On::All || m.main).collect();
        // the bars first, then the docks of the bottom: the ones at the sides stand between them
        on.sort_by_key(|(_, s)| match s.kind {
            Kind::Bar => 0,
            Kind::Dock => 1 + u8::from(s.edge.side()),
        });
        for (n, s) in on {
            match (s.kind, s.edge) {
                (Kind::Bar, Edge::Top) => {
                    all.push((Part::Bar(n), [l, top, r, top + s.size]));
                    top += s.size;
                }
                (Kind::Bar, _) => {
                    all.push((Part::Bar(n), [l, bottom - s.size, r, bottom]));
                    bottom -= s.size;
                }
                (Kind::Dock, edge) if edge.side() => {
                    let room = bottom - top;
                    let (spots, icon, _) = self.fit(s, room);
                    let long = (Self::rest(&spots, icon).1 + 2.0 * SIDE).min(room);
                    let y = top + (room - long) / 2.0;
                    let deep = (self.dock_tall(s) + NAMES).min(r - l);
                    if edge == Edge::Left {
                        all.push((Part::Dock(n), [left, y, left + deep, y + long]));
                        left += self.dock_tall(s);
                    } else {
                        all.push((Part::Dock(n), [right - deep, y, right, y + long]));
                        right -= self.dock_tall(s);
                    }
                }
                (Kind::Dock, _) => {
                    let wide = r - l;
                    let (spots, icon, _) = self.fit(s, wide);
                    let w = (Self::rest(&spots, icon).1 + 2.0 * SIDE).min(wide);
                    let x = l + (wide - w) / 2.0;
                    all.push((Part::Dock(n), [x, bottom - self.dock_tall(s) - OVER, x + w, bottom]));
                    bottom -= self.dock_tall(s);
                }
            }
        }
        if self.config.bars == Layout::Windows {
            [left, top, right, bottom] = m.work.map(|x| x as f32 / k);
        }
        (all, [left, top, right, bottom])
    }
    /// Where the words of the songs go: over their player, or under it when there is no room over it.
    fn words_box(player: Box4, f: f32, [l, t, r, b]: Box4, taken: &[Box4]) -> Option<Box4> {
        let wide = (player[2] - player[0]).max((460.0 * f).min(r - l));
        let x = ((player[0] + player[2] - wide) / 2.0).min(r - wide).max(l);
        let high = 62.0 * f;
        [player[1] - 12.0 - high, player[3] + 12.0].into_iter().map(|y| [x, y, x + wide, y + high]).find(|w| w[1] >= t && w[3] <= b && !taken.iter().any(|o| place::touch(*o, *w)))
    }
    fn place_at(&self, m: &Monitor, k: f32, news: &News, u: f32) -> Vec<(Part, [i32; 4], f32)> {
        let [l, t, r, b] = m.at.map(|x| x as f32 / k);
        let (surfaces, area) = self.edges(m, k);
        let [left, top, right, bottom] = area;
        let mut all: Vec<(Part, Box4, f32)> = surfaces.into_iter().map(|(p, b)| (p, b, 1.0)).collect();
        let hour = match self.config.custom.clock {
            Clock::Main => m.main,
            Clock::All => true,
            Clock::Off => false,
        };
        if self.config.widgets {
            let tall = r - l < b - t;
            let p = &self.theme.wallpaper.place;
            let [x, y] = if tall { p.portrait } else { p.landscape };
            let round = p.radius * (r - l).min(b - t);
            let (x, y) = (l + (r - l) * x, t + (b - t) * y);
            let ring = [x - round, y - round, x + round, y + round];
            if hour {
                // a ring at the side of the monitor shows only a part of itself: the hour is whole in that part
                let up = (round * 0.5).min(y - t).min(b - y);
                all.push((Part::Clock, [(x - round).max(l), y - up, (x + round).min(r), y + up], 1.0));
            }
            let widgets = self.profile().map_or(&[][..], |p| &p.widgets);
            let lyrics = |w: &Widget| player(w) && w.on("lyrics") && self.memory.lyrics != Some(false);
            let free = |b: Box4| custom::past(ring, b) == b[1];

            // the ones that the person put somewhere are where the person said, over each other or over the ring
            let mut fixed: Vec<Box4> = vec![];
            let mut singers = vec![];
            for (n, w) in widgets.iter().enumerate().filter(|w| self.here(w.1, m) && !self.unheard(w.1, news)) {
                let Some(at) = &w.place else { continue };
                let [wide, high] = [w.wide(), self.tall(w, news).max(1.0)];
                let f = (self.size_chosen() * w.zoom()).min((right - left) / wide).min((bottom - top) / high).max(0.05);
                let b = at.at([wide * f, high * f], area);
                if lyrics(w) {
                    singers.push((b, f));
                }
                fixed.push(b);
                all.push((Part::Widget(n), b, f));
            }
            let mut sung = false;
            for (b, f) in singers {
                if !sung && let Some(words) = Self::words_box(b, f, area, &fixed) {
                    all.push((Part::Words, words, f));
                    fixed.push(words);
                    sung = true;
                }
            }

            let loose = |w: &Widget| m.main && w.place.is_none() && !self.unheard(w, news);
            let below = |w: &Widget| w.at.split(' ').next() == Some("bottom");
            let hit = |l: &[Box4], b: Box4| l.iter().find(|o| place::touch(**o, b)).copied();
            // the ones of the bottom first: on a small monitor the ones of the sides end over them
            let mut taken: Vec<Box4> = vec![];
            for (n, w) in widgets.iter().enumerate().filter(|w| loose(w.1) && below(w.1)) {
                let f = u * w.zoom();
                let [wide, h] = [w.wide() * f, self.tall(w, news) * f];
                let y = bottom - h - 24.0;
                let at = |x: f32| [x, y, x + wide, y + h];
                let middle = at(left + (right - left - wide) / 2.0);
                // beside a ring that comes down to here
                let beside = [middle, at(left + 28.0 + self.aside), at(right - 28.0 - wide)];
                let open = |b: &Box4| hit(&fixed, *b).is_none() && hit(&taken, *b).is_none();
                let mut b = beside.into_iter().find(|b| free(*b) && open(b)).or_else(|| beside.into_iter().find(open)).unwrap_or(middle);
                // over what is there, when there is no room beside it
                while let Some(o) = hit(&fixed, b).or_else(|| hit(&taken, b)).filter(|o| o[1] - 14.0 - h >= top) {
                    b = [b[0], o[1] - 14.0 - h, b[2], o[1] - 14.0];
                }
                if b[1] < top {
                    continue;
                }
                if !sung && lyrics(w) && let Some(words) = Self::words_box(b, f, area, &[&fixed[..], &taken].concat()).filter(|x| free(*x)) {
                    all.push((Part::Words, words, f));
                    taken.push(words);
                    sung = true;
                }
                taken.push(b);
                all.push((Part::Widget(n), b, f));
            }
            // each one under the ones that are over it: on a narrow monitor the two sides are only one column
            let mut sides: Vec<Box4> = vec![];
            let side_x = |w: &Widget, wide: f32| if w.at.split(' ').next() == Some("right") { right - 28.0 - wide } else { (left + 28.0 + self.aside).min(right - 28.0 - wide) };
            for (n, w) in widgets.iter().enumerate().filter(|w| loose(w.1) && !below(w.1)) {
                let f = u * w.zoom();
                let [wide, mut h] = [w.wide() * f, self.tall(w, news) * f];
                let x = side_x(w, wide);
                let same = |b: &&Box4| b[0] < x + wide && b[2] > x;
                let y = sides.iter().filter(same).map(|b| b[3] + 14.0).fold(top + 32.0, f32::max);
                let end = taken.iter().filter(same).map(|t| t[1] - 14.0).fold(bottom - 16.0, f32::min);
                let under = |h: f32| {
                    let mut y = y;
                    // under one of them it may meet the ring, and the other way round
                    loop {
                        y = custom::past(ring, [x, y, x + wide, y + h]).max(y);
                        let Some(o) = hit(&fixed, [x, y, x + wide, y + h]) else { return y };
                        y = o[3] + 14.0;
                    }
                };
                let mut rows = self.game_lines(w, news);
                if rows > 1 {
                    // the games lose lines before anything leaves the screen, and leave room for what comes under them
                    let after: f32 = widgets[n + 1..].iter().filter(|o| loose(o) && !below(o)).map(|o| (o, o.wide() * u * o.zoom())).filter(|(o, wide_o)| { let at = side_x(o, *wide_o); at < x + wide && at + wide_o > x }).map(|(o, _)| self.tall(o, news) * u * o.zoom() + 14.0).sum();
                    let least = self.height(w, news, 1) * f;
                    let end = if under(least) + least <= end - after { end - after } else { end };
                    while rows > 1 && under(h) + h > end {
                        rows -= 1;
                        h = self.height(w, news, rows) * f;
                    }
                }
                let y = under(h);
                // what does not fit is not drawn over the dock
                if y + h > end {
                    continue;
                }
                let b = [x, y, x + wide, y + h];
                if !sung && lyrics(w) && let Some(words) = Self::words_box(b, f, area, &[&fixed[..], &taken, &sides].concat()).filter(|x| free(*x)) {
                    all.push((Part::Words, words, f));
                    sides.push(words);
                    sung = true;
                }
                sides.push(b);
                all.push((Part::Widget(n), b, f));
            }
        }
        all.into_iter().map(|(p, b, f)| (p, b.map(|x| (x * k).round() as i32), k * f)).collect()
    }

    /// Draws one of them in `size`, and says what can be clicked.
    pub fn paint(&self, part: &Part, [w, h]: [f32; 2], news: &News, hot: Lit) -> Vec<Hit<Act>> {
        let (k, mut hits) = (&self.kit, vec![]);
        match part {
            Part::Bar(n) => {
                let all = self.surfaces();
                let Some(s) = all.get(*n) else { return hits };
                let (c, a) = fill(&s.fill).map_or((k.ink(Ink::Ground), 0.8), |(n, a)| (k.named(n), a));
                k.fill([0.0, 0.0, w, h], 0.0, c, a);
                let y = if s.edge == Edge::Top { h - 1.0 } else { 0.0 };
                k.fill([0.0, y, w, y + 1.0], 0.0, k.ink(Ink::Line), 0.6);
                let ([a, b, c], [aw, bw, cw]) = self.groups(s, w, news);
                k.put(&c, [w - 10.0 - cw, 0.0, w - 10.0, h], hot, &mut hits);
                let left = middle(w, [aw, bw, cw]);
                k.put(&b, [left, 0.0, left + bw, h], hot, &mut hits);
                k.put(&a, [10.0, 0.0, 10.0 + aw, h], hot, &mut hits);
            }
            Part::Dock(n) => {
                let all = self.surfaces();
                if let Some(s) = all.get(*n) {
                    self.dock(s, w, h, hot, &mut hits);
                }
            }
            Part::Widget(n) => {
                let Some(x) = self.profile().and_then(|p| p.widgets.get(*n)) else { return hits };
                self.lit_widget(x, [w, h], news, hot, &mut hits);
            }
            Part::Clock => {
                // of the drawing: the ring is around it
                let size = w * 0.193;
                let t = self.time;
                k.text(&self.hour(t), Face::Display, size, k.ink(Ink::Strong), [0.0, h * 0.5 - size * 0.86, w, h], Side::Center);
                let small = (size * 0.25).clamp(11.0, 18.0);
                k.text(&self.date(w * 0.78, small), Face::Text, small, k.ink(Ink::Muted), [0.0, h * 0.5 + size * 0.42, w, h], Side::Center);
            }
            Part::Words => {
                let Some(s) = &news.song else { return hits };
                if self.memory.lyrics.is_none() {
                    let ask = Node::Col(4.0, vec![
                        Node::Text(self.tx("Mostrar a letra das músicas?", "Show the words of the songs?").into(), Face::Medium, 13.0, Ink::Text, Side::Center),
                        Node::Row(6.0, vec![
                            grown(Node::Space(1.0)),
                            button(Act::Words(true), self.tx("O nome da música vai para lrclib.net", "The name of the song goes to lrclib.net"), true, pad([12.0, 5.0, 12.0, 5.0], text(self.tx("Sim, buscar em lrclib.net", "Yes, look in lrclib.net"), Face::Medium, 12.0, Ink::Strong))),
                            button(Act::Words(false), "", false, pad([12.0, 5.0, 12.0, 5.0], text(self.tx("Não", "No"), Face::Text, 12.0, Ink::Muted))),
                            grown(Node::Space(1.0)),
                        ]),
                    ]);
                    k.put(&ask, [0.0, 4.0, w, h], hot, &mut hits);
                    return hits;
                }
                let (a, b) = sung(&s.words, s.now());
                k.text(a, Face::Display, 21.0, k.ink(Ink::Strong), [0.0, 4.0, w, h], Side::Center);
                k.text(b, Face::Text, 13.0, k.ink(Ink::Muted), [0.0, 36.0, w, h], Side::Center);
            }
            Part::Tip => {
                self.panel([0.0, 0.0, w, h], 8.0, 0.97);
                k.text(&self.tip, Face::Medium, 12.0, k.ink(Ink::Strong), [0.0, 4.5, w, h], Side::Center);
            }
            Part::Edit(n) => self.edit_paint(*n, [w, h], news, hot, &mut hits),
            Part::Switch => self.switcher(w, h, hot, &mut hits),
            Part::Pop => {
                if matches!(self.pop, Some(Pop::Start)) {
                    self.start(w, h, hot, &mut hits);
                    return hits;
                }
                self.panel([0.0, 0.0, w, h], 12.0, 1.0); // the hour under it would be read through
                if let Some(n) = self.popped([w, h]) {
                    k.put(&n, [0.0, 0.0, w, h], hot, &mut hits);
                }
            }
            Part::Sub(n) => {
                self.panel([0.0, 0.0, w, h], 12.0, 1.0); // the hour under it would be read through
                if let Some(key) = self.subs.get(*n) {
                    k.put(&self.menu(&self.kids(key), n + 1, [w, h]), [0.0, 0.0, w, h], hot, &mut hits);
                }
            }
        }
        hits
    }
    /// A widget with its ground in `size`, where the drawing is now. It needs no place in the set in use: the gallery of the
    /// editor draws them too.
    pub(super) fn draw_widget(&self, w: &Widget, size: [f32; 2], news: &News, hits: &mut Vec<Hit<Act>>) {
        self.lit_widget(w, size, news, &[], hits);
    }
    fn lit_widget(&self, x: &Widget, [w, h]: [f32; 2], news: &News, hot: Lit, hits: &mut Vec<Hit<Act>>) {
        match x.pick("ground") {
            "none" => {}
            "solid" => self.panel([0.0, 0.0, w, h], 14.0, 1.0),
            _ => self.panel([0.0, 0.0, w, h], 14.0, self.config.custom.widget_fill.unwrap_or(0.82).clamp(0.0, 1.0)),
        }
        // as many lines of games as its place was made for; the place is in whole pixels
        let mut rows = self.game_lines(x, news);
        while rows > 1 && self.height(x, news, rows) > h + 2.0 {
            rows -= 1;
        }
        self.kit.put(&self.widget(x, news, rows), [0.0, 0.0, w, h], hot, hits);
    }
    /// Its height at a scale of 1.
    pub(super) fn tall(&self, w: &Widget, news: &News) -> f32 {
        self.height(w, news, usize::MAX)
    }
    pub(super) fn panel(&self, b: Box4, round: f32, a: f32) {
        self.kit.fill(b, round, self.kit.ink(Ink::Panel), a);
        self.kit.edge(b, round, self.kit.ink(Ink::Line), 1.0);
    }

    // ------------------------------------------------------------- the bar
    /// The three groups of a bar and how wide each one is. On a narrow monitor (on its side, or with big letters) they say less
    /// until none is over another: first the song, then the names of the profiles, and at last the icons are smaller.
    fn groups(&self, s: &Surface, w: f32, news: &News) -> ([Node<Act>; 3], [f32; 3]) {
        let programs = |l: &[desk_model::shell::Item]| l.iter().any(|i| i.what == "pinned");
        let row = |l: &[desk_model::shell::Item], s: &Surface, tight, out| Node::Row(if s.size > 40.0 { 6.0 } else { 2.0 }, l.iter().filter_map(|i| self.item(&i.what, s, news, tight, out)).collect());
        let mut s = s.clone();
        let (mut tight, mut out) = (0, 0);
        loop {
            let all = [row(&s.start, &s, tight, out), row(&s.center, &s, tight, out), row(&s.end, &s, tight, out)];
            let wide = [0, 1, 2].map(|n| self.kit.size(&all[n], 1e5)[0]);
            let lack = lack(w, wide);
            if lack <= 0.0 {
                return (all, wide);
            }
            match tight {
                // at last only the chosen set
                0..=4 => tight += 1,
                5 if !programs(&s.center) && !s.center.is_empty() => s.center.clear(),
                _ if (programs(&s.start) || programs(&s.center)) && s.icon > 26.0 => s.icon = (s.icon - 2.0).max(26.0),
                // the last programs wait behind one more button
                _ if (programs(&s.start) || programs(&s.center)) && out < self.tiles.len() => out = (out + (lack / (s.icon + 10.0)).max(1.0) as usize).min(self.tiles.len()),
                _ => {
                    // nothing more to take away: the end is the one that is always whole
                    let room = (w - 40.0 - wide[2]).max(0.0);
                    let a = wide[0].min(room);
                    return (all, [a, wide[1].min(room - a), wide[2]]);
                }
            }
        }
    }
    /// `tight`: how much a bar that is too narrow leaves out. `out`: how many programs have no place on it.
    fn item(&self, what: &str, s: &Surface, news: &News, tight: u8, out: usize) -> Option<Node<Act>> {
        let tall = s.size > 40.0;
        let y = if tall { 8.0 } else { 4.0 };
        let small = |n: Node<Act>| pad([8.0, y, 8.0, y], n);
        let icon = |n: &'static str| Node::Icon(n, 16.0, Ink::Text);
        let time = self.time;
        Some(match what {
            "mark" => button(Act::Mark, "DarkHub", false, small(Node::Icon("DarkHubMark", 16.0, Ink::Strong))),
            "launcher" => button(Act::Start, self.tx("Iniciar", "Start"), false, small(Node::Icon("LayoutGrid", if tall { 22.0 } else { 16.0 }, Ink::Corona))),
            "separator" => pad([4.0, 0.0, 4.0, 0.0], Node::Text("|".into(), Face::Text, 13.0, Ink::Line, Side::Center)),
            "active-app" => {
                let name = self.front.as_ref().map_or_else(|| self.tx("Área de trabalho", "Desktop").to_string(), |w| self.name(&w.key, w.exe.rsplit('\\').next().unwrap_or_default().trim_end_matches(".exe")));
                pad([8.0, y, 8.0, y], text(short(&name, if tight > 2 { 16 } else { 40 }), Face::Strong, 12.5, Ink::Strong))
            }
            "profiles" if self.config.widgets && self.theme.profiles.len() > 1 => {
                let now = self.profile().map(|p| p.id.clone());
                let count = self.theme.profiles.len();
                Node::Row(2.0, self.theme.profiles.iter().enumerate().filter(|(_, p)| tight < 5 || now.as_ref() == Some(&p.id)).map(|(n, p)| {
                    let on = now.as_ref() == Some(&p.id);
                    let name = Theme::said(&p.name, if self.lang == Lang::Pt { "pt-BR" } else { "en-US" });
                    let i = if on { Ink::Strong } else { Ink::Muted };
                    // alone, it goes to the next one: pressing the chosen one would do nothing
                    let to = if tight < 5 { n } else { (n + 1) % count };
                    button(Act::Profile(to), name, on, if tight > 1 { small(Node::Icon(drawing(&p.icon), 15.0, i)) } else { pad([8.0, y, 9.0, y], Node::Row(7.0, vec![Node::Icon(drawing(&p.icon), 15.0, i), text(name, Face::Medium, 12.5, i)])) })
                }).collect())
            }
            "tray" => button(Act::Tray, self.tx("Ícones ocultos", "Hidden icons"), false, small(icon(if s.edge == Edge::Top { "ChevronDown" } else { "ChevronUp" }))),
            "media-mini" => {
                let s = news.song.as_ref().filter(|s| s.playing)?;
                // on a narrow bar the name of the song is what says the least
                let max = [28, 14, 14, 0, 0][usize::from(tight.min(4))];
                if max == 0 {
                    return Some(button(Act::Press(Press::Toggle), &s.title, false, small(icon("Music"))));
                }
                let t = short(&s.title, max);
                button(Act::Press(Press::Toggle), self.tx("Pausar", "Pause"), false, small(Node::Row(7.0, vec![icon("Music"), text(t, Face::Text, 12.5, Ink::Muted)])))
            }
            "network" => {
                let (i, c) = match self.pc.net {
                    0 => ("Globe", Ink::Muted),
                    1 => ("Network", Ink::Text),
                    _ => ("Wifi", Ink::Text),
                };
                button(Act::Quick, if self.pc.net == 0 { self.tx("Sem rede. Abre os ajustes rápidos", "No network. Opens the quick settings") } else { self.tx("Rede e ajustes rápidos", "Network and quick settings") }, false, small(Node::Icon(i, 16.0, c)))
            }
            "volume" if self.pc.sound => button(Act::Volume, self.tx("Volume: a roda muda, o clique silencia, o botão direito tem mais", "Volume: the wheel changes it, a click mutes, the right button has more"), false, small(Node::Row(6.0, vec![Node::Icon("Volume", 16.0, if self.pc.mute { Ink::Muted } else { Ink::Text }), text(if self.pc.mute { self.tx("mudo", "mute").to_string() } else { format!("{:.0}", self.pc.volume * 100.0) }, Face::Mono, 11.5, Ink::Muted)]))),
            "battery" => {
                let (v, plugged) = self.pc.battery?;
                let c = if v < 0.15 && !plugged { Ink::Bad } else { Ink::Text };
                button(Act::Charge, if plugged { self.tx("Bateria, na tomada", "Battery, plugged in") } else { self.tx("Bateria", "Battery") }, false, small(Node::Row(6.0, vec![Node::Icon(if plugged { "Zap" } else { "Battery" }, 16.0, c), text(format!("{:.0}%", v * 100.0), Face::Mono, 11.5, Ink::Muted)])))
            }
            "clock" => button(Act::Bell, self.tx("Avisos e calendário", "Notifications and calendar"), false, small(text(format!("{}  {}", self.short_date(), self.hour(time)), Face::Mono, 12.0, Ink::Text))),
            "notifications" => button(Act::Bell, self.tx("Avisos e calendário", "Notifications and calendar"), false, small(icon("Bell"))),
            "pinned" | "running" => {
                let seen = self.tiles.len() - out;
                let mine = |t: &Tile| t.pinned == (what == "pinned");
                let mut l: Vec<_> = self.tiles[..seen].iter().filter(|t| mine(t)).map(|t| {
                    let size = s.icon - 8.0;
                    let on = self.is_front(t);
                    let face = match self.drawn(t) {
                        Some(d) => Node::Icon(d, size - 2.0, Ink::Corona),
                        None => Node::Picture { key: t.key.clone(), size: [size, size], round: 0.0, or: "AppWindow" },
                    };
                    let bead = if t.open.is_empty() { Node::Space(3.0) } else if self.called(t) { Node::Dash(14.0, Ink::Iris) } else if on { Node::Dash(14.0, Ink::Corona) } else { Node::Dash(5.0, Ink::Muted) };
                    button(Act::App(t.key.clone()), &t.name, on, pad([7.0, 6.0, 7.0, 2.0], Node::Col(3.0, vec![face, bead])))
                }).collect();
                if self.tiles[seen..].first().is_some_and(mine) {
                    let rest = self.tiles[seen..].iter().map(|t| t.key.clone()).collect();
                    l.push(button(Act::More(rest), self.tx("Mais programas", "More programs"), false, pad([5.0, y, 5.0, y], icon("MoreHorizontal"))));
                }
                if l.is_empty() {
                    return None;
                }
                Node::Row(4.0, l)
            }
            _ => return None,
        })
    }
    fn called(&self, t: &Tile) -> bool {
        t.open.iter().any(|w| self.calls.contains(&w.0))
    }
    pub fn is_front(&self, t: &Tile) -> bool {
        self.front.as_ref().is_some_and(|f| t.open.iter().any(|w| w.0 == f.h))
    }
    fn drawn(&self, t: &Tile) -> Option<&'static str> {
        super::apps::drawing(&t.exe).filter(|_| self.config.tinted)
    }
    fn hour(&self, t: Time) -> String {
        hour_of(t, self.config.custom.half_day, None)
    }
    fn short_date(&self) -> String {
        self.short_date_of(self.time)
    }
    fn short_date_of(&self, t: Time) -> String {
        const D: [[&str; 7]; 2] = [["dom", "seg", "ter", "qua", "qui", "sex", "sáb"], ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]];
        const M: [[&str; 12]; 2] = [["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"], ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]];
        let l = self.lang as usize;
        let (d, m) = (D[l][usize::from(t.week) % 7], M[l][usize::from(t.month.max(1) - 1) % 12]);
        // the order of the long one
        if self.lang == Lang::Pt { format!("{d} {} {m}", t.day) } else { format!("{d} {m} {}", t.day) }
    }
    /// The day in words, or as in the bar inside a small ring.
    fn date(&self, room: f32, size: f32) -> String {
        self.date_of(self.time, room, size)
    }
    fn date_of(&self, t: Time, room: f32, size: f32) -> String {
        Some(self.long_date_of(t)).filter(|d| self.kit.wide(d, Face::Text, size)[0] <= room).unwrap_or_else(|| self.short_date_of(t))
    }
    #[cfg(test)]
    fn long_date(&self) -> String {
        self.long_date_of(self.time)
    }
    fn long_date_of(&self, t: Time) -> String {
        const D: [[&str; 7]; 2] = [["domingo", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado"], ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]];
        const M: [[&str; 12]; 2] = [["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"], ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"]];
        let (d, m) = (D[self.lang as usize][usize::from(t.week) % 7], M[self.lang as usize][usize::from(t.month.max(1) - 1) % 12]);
        if self.lang == Lang::Pt { format!("{d}, {} de {m}", t.day) } else { format!("{d}, {m} {}", t.day) }
    }

    // ------------------------------------------------------------ the dock
    fn dock(&self, s: &Surface, w: f32, h: f32, hot: Lit, hits: &mut Vec<Hit<Act>>) {
        let k = &self.kit;
        let side = s.edge.side();
        let long = if side { h } else { w };
        // everything is counted along the dock and from its edge of the screen, and then turned to where it is
        let at_of = |along: [f32; 2], deep: [f32; 2]| turned(s.edge, [w, h], along, deep);
        let (spots, icon, out) = self.fit(s, long);
        let (rest, wide) = Self::rest(&spots, icon);
        let left = (long - wide) / 2.0;
        let tall = icon + 22.0;
        let mouse = self.wave.x - left;
        let up = self.wave.up;
        let sizes: Vec<f32> = rest.iter().zip(&spots).map(|((x, w), p)| if *p == Spot::Line { 1.0 } else { 1.0 + (grow((x + w / 2.0) / (icon + 8.0), mouse / (icon + 8.0), s.magnify) - 1.0) * up }).collect();
        // what is under the mouse stays under it: the icons open to both sides
        let (mut before, mut total) = (0.0, 0.0);
        for ((x, w), g) in rest.iter().zip(&sizes) {
            let more = w * (g - 1.0);
            total += more;
            before += more * ((mouse - x) / w).clamp(0.0, 1.0);
        }
        // from the edge to the panel, less as it goes away
        let base = s.float - self.wave.away * (tall + s.float + 4.0);
        let from = left - before;
        let panel = at_of([from, from + wide + total], [base, base + tall]);
        let (c, a) = fill(&s.fill).map_or((k.ink(Ink::Panel), 0.82), |(n, a)| (k.named(n), a));
        k.fill(panel, s.icon * 0.42, c, a);
        k.edge(panel, s.icon * 0.42, k.ink(Ink::Line), 1.0);
        let (mut x, mut label) = (from + 12.0, None);
        for ((_, w_rest), (g, p)) in rest.iter().zip(sizes.iter().zip(&spots)) {
            let size = w_rest * g;
            if *p == Spot::Line {
                k.fill(at_of([x + 3.0, x + 4.0], [base + 16.0, base + tall - 14.0]), 0.0, k.ink(Ink::Line), 1.0);
                x += w_rest + 8.0;
                continue;
            }
            let at = at_of([x, x + size], [base + 11.0, base + 11.0 + size]);
            let (act, tip, draw, tile) = match p {
                Spot::Launcher => (Act::Start, self.tx("Iniciar", "Start").to_string(), Some("LayoutGrid"), None),
                Spot::Bin => (Act::Bin, self.tx("Lixeira", "Recycle Bin").to_string(), Some("Trash2"), None),
                Spot::More => (Act::More(out.iter().map(|n| self.tiles[*n].key.clone()).collect()), self.tx("Mais programas", "More programs").to_string(), Some("MoreHorizontal"), None),
                Spot::App(n) => (Act::App(self.tiles[*n].key.clone()), self.tiles[*n].name.clone(), self.drawn(&self.tiles[*n]), Some(&self.tiles[*n])),
                Spot::Line => unreachable!("drawn above"),
            };
            // what is open is right above the dock, and the name would be over its last line. The windows leave it its place
            if matches!(self.pop, None | Some(Pop::Windows(..))) && hot.last().is_some_and(|l| l.0 == hits.len()) {
                label = Some((at, tip.clone()));
            }
            // down to the very edge of the screen: the mouse needs no aim
            hits.push(Hit { at: at_of([x - 4.0, x + size + 4.0], [0.0, base + 11.0 + size]), act, tip });
            let front = tile.is_some_and(|t| self.is_front(t));
            if draw.is_some() || self.config.tinted {
                k.fill(at, size * 0.24, k.ink(Ink::Raised), 1.0);
                if front {
                    k.edge(at, size * 0.24, k.ink(Ink::Corona), 0.55);
                }
            }
            let c = [(at[0] + at[2]) / 2.0, (at[1] + at[3]) / 2.0];
            match draw {
                Some(d) => {
                    let ink = if *p == Spot::Bin && !self.pc.bin { Ink::Muted } else { Ink::Corona };
                    k.icon(d, c, (size * 0.54).round(), k.ink(ink));
                }
                None => {
                    let m = if self.config.tinted { size * 0.19 } else { size * 0.02 };
                    let key = tile.map_or("", |t| t.key.as_str());
                    if !k.picture(key, [at[0] + m, at[1] + m, at[2] - m, at[3] - m], 0.0, 1.0) {
                        k.icon("AppWindow", c, (size * 0.5).round(), k.ink(Ink::Muted));
                    }
                }
            }
            if let Some(t) = tile.filter(|t| !t.open.is_empty()) {
                let n = t.open.len().min(3) as f32;
                let (r, ink) = if self.called(t) { (3.0, Ink::Iris) } else if front { (2.5, Ink::Corona) } else { (2.0, Ink::Muted) };
                for i in 0..n as usize {
                    let along = x + size / 2.0 + (i as f32 - (n - 1.0) / 2.0) * 6.0;
                    let [l, t, r2, b] = at_of([along, along], [base + 5.5, base + 5.5]);
                    k.dot([(l + r2) / 2.0, (t + b) / 2.0], r, k.ink(ink), 1.0);
                }
            }
            x += size + 8.0;
        }
        if let Some((at, t)) = label {
            let tw = k.wide(&t, Face::Medium, 12.0)[0] + 20.0;
            let cy = ((at[1] + at[3]) / 2.0 - 12.5).clamp(0.0, (h - 25.0).max(0.0));
            // over the icon, or beside it to the inside
            let b = match s.edge {
                Edge::Left => [at[2] + 9.0, cy, (at[2] + 9.0 + tw).min(w), cy + 25.0],
                Edge::Right => [(at[0] - 9.0 - tw).max(0.0), cy, at[0] - 9.0, cy + 25.0],
                _ => {
                    let l = ((at[0] + at[2]) / 2.0 - tw / 2.0).clamp(0.0, (w - tw).max(0.0));
                    [l, at[1] - 34.0, l + tw, at[1] - 9.0]
                }
            };
            // from one icon to the next the name stays lit
            let a = hot.iter().map(|l| l.1).sum::<f32>().min(1.0) * ((up - 0.25) / 0.5).clamp(0.0, 1.0);
            k.fill(b, 8.0, k.ink(Ink::Panel), 0.97 * a);
            k.edge(b, 8.0, k.ink(Ink::Line), a);
            let c = k.ink(Ink::Strong);
            k.text(&t, Face::Medium, 12.0, D2D1_COLOR_F { a: c.a * a, ..c }, [b[0], b[1] + 4.5, b[2], b[3]], Side::Center);
        }
    }
    /// Which of the pinned programs is at `along_pos` of a dock at rest. `along_size`: the width of its window, or its height
    /// for a dock at a side, and `along_pos` is counted the same way.
    pub fn pin_at(&self, s: &Surface, along_size: f32, along_pos: f32) -> usize {
        let (spots, icon, _) = self.fit(s, along_size);
        let (rest, wide) = Self::rest(&spots, icon);
        let left = (along_size - wide) / 2.0;
        let pins: Vec<_> = spots.into_iter().zip(rest).filter(|(p, _)| matches!(p, Spot::App(n) if self.tiles[*n].pinned)).collect();
        pins.iter().filter(|(_, (at, w))| left + at + w < along_pos).count().min(pins.len().saturating_sub(1))
    }
    /// Where the panel of a dock at rest is inside its window, to its edge of the screen: only there does the mouse count.
    pub fn dock_box(&self, s: &Surface, w: f32, h: f32) -> Box4 {
        let long = if s.edge.side() { h } else { w };
        let (spots, icon, _) = self.fit(s, long);
        let wide = Self::rest(&spots, icon).1;
        turned(s.edge, [w, h], [(long - wide) / 2.0, (long + wide) / 2.0], [0.0, s.float + icon + 22.0])
    }

    // --------------------------------------------------------- the widgets
    fn head(&self, icon: &'static str, name: &str, side: String) -> Node<Act> {
        Node::Row(8.0, vec![Node::Icon(icon, 16.0, Ink::Muted), grown(text(name, Face::Strong, 13.0, Ink::Strong)), text(side, Face::Text, 12.0, Ink::Muted)])
    }
    fn rows(&self, l: Vec<Node<Act>>, none: &str) -> Node<Act> {
        if l.is_empty() {
            return pad([0.0, 6.0, 0.0, 4.0], text(none, Face::Text, 12.5, Ink::Muted));
        }
        let mut all = vec![];
        for (n, x) in l.into_iter().enumerate() {
            if n > 0 {
                all.push(Node::Rule);
            }
            all.push(x);
        }
        Node::Col(0.0, all)
    }
    /// The lines of games that their widget has when nothing is in its way. Any other widget has one.
    fn game_lines(&self, w: &Widget, news: &News) -> usize {
        if w.name() != "library" {
            return 1;
        }
        let c = self.config.custom.games_of(w);
        news.picks_of(&c).len().min(c.many(4)).div_ceil(tiles(c.size).0).max(1)
    }
    fn height(&self, w: &Widget, news: &News, rows: usize) -> f32 {
        self.kit.size(&self.widget(w, news, rows), w.wide())[1].ceil()
    }
    /// `rows`: of games, at most.
    fn widget(&self, w: &Widget, news: &News, rows: usize) -> Node<Act> {
        let body = |l| pad([16.0, 14.0, 16.0, 14.0], Node::Col(8.0, l));
        let row = |act: Act, tip: &str, l: Vec<Node<Act>>| button(act, tip, false, pad([0.0, 7.0, 0.0, 7.0], Node::Row(10.0, l)));
        let percent = |v: f32| format!("{:.0}%", (v * 100.0).clamp(0.0, 100.0).abs());
        // the head is there unless the person took it away
        let titled = |head: Node<Act>, rest: Vec<Node<Act>>| body(w.on("title").then_some(head).into_iter().chain(rest).collect());
        match w.name() {
            "player" => self.player(w, news),
            "clock" => self.clock(w),
            "repos" => {
                let l = news.repos.iter().take(w.count("show")).map(|r| {
                    let line = match (r.changed, r.ahead) {
                        (Some(n), a) => {
                            let files = match n {
                                0 => self.tx("em dia", "up to date").into(),
                                1 => self.tx("1 arquivo mudado", "1 changed file").into(),
                                n => self.tx("{n} arquivos mudados", "{n} changed files").replace("{n}", &n.to_string()),
                            };
                            if a > 0 { format!("{}, {files}, {}", r.branch, self.tx("{n} para enviar", "{n} to push").replace("{n}", &a.to_string())) } else { format!("{}, {files}", r.branch) }
                        }
                        (None, _) => r.branch.clone(),
                    };
                    let (mark, ink) = if r.behind > 0 { (self.tx("atrasado", "behind"), Ink::Warn) } else if r.ahead > 0 { (self.tx("enviar", "push"), Ink::Corona) } else if r.changed.unwrap_or(0) > 0 { (self.tx("mudado", "changed"), Ink::Warn) } else { (self.tx("em dia", "clean"), Ink::Ok) };
                    row(Act::Open(r.dir.to_string_lossy().into_owned(), String::new()), "", vec![grown(Node::Col(1.0, vec![text(&r.name, Face::Medium, 13.0, Ink::Text), text(line, Face::Text, 12.0, Ink::Muted)])), text(mark, Face::Mono, 12.0, ink)])
                }).collect::<Vec<_>>();
                let n = l.len();
                titled(self.head("Route", self.tx("Repositórios", "Repositories"), if n > 0 { self.tx("{n} recentes", "{n} recent").replace("{n}", &n.to_string()) } else { String::new() }), vec![self.rows(l, self.tx("Nenhum projeto com Git encontrado", "No project with Git found"))])
            }
            "ports" => {
                let l = news.ports.iter().take(w.count("show")).map(|(n, p)| row(Act::Open(format!("http://localhost:{p}"), String::new()), self.tx("Abrir no navegador", "Open in the browser"), vec![grown(text(n, Face::Medium, 13.0, Ink::Text)), text(p.to_string(), Face::Mono, 12.0, Ink::Muted)])).collect();
                titled(self.head("Plug", self.tx("Portas em uso", "Ports in use"), "localhost".into()), vec![self.rows(l, self.tx("Nenhum servidor aberto", "No server open"))])
            }
            "machine" => self.machine(w, news),
            "gpu" => {
                let head = |side: String| self.head("Gpu", self.tx("Placa de vídeo", "Graphics card"), side);
                let Some(g) = &news.machine.gpu else { return titled(head(String::new()), vec![self.rows(vec![], self.tx("O Windows não informou a placa", "Windows gave no data about the card"))]) };
                let gb = |b: u64| format!("{:.1}", b as f64 / 1_073_741_824.0).replace('.', self.tx(",", "."));
                let fact = |v: String, n: &str| Node::Col(1.0, vec![text(v, Face::Mono, 15.0, Ink::Text), text(n, Face::Text, 11.5, Ink::Muted)]);
                let mut facts = vec![fact(percent(g.busy), self.tx("uso", "use"))];
                facts.extend(g.power.filter(|_| w.on("power")).map(|p| fact(format!("{p}%"), self.tx("energia", "power"))));
                facts.extend(g.fan.filter(|_| w.on("fan")).map(|f| fact(f.to_string(), "rpm")));
                let big = g.heat.filter(|_| w.on("heat")).map_or(percent(g.busy), |t| format!("{t} °C"));
                let mut l = vec![Node::Row(8.0, vec![text(big, Face::Mono, 32.0, Ink::Strong)]), Node::Even(8.0, facts)];
                if w.on("graph") {
                    l.push(Node::Graph { tall: 48.0, of: vec![news.past[1].clone()] });
                }
                if w.on("memory") {
                    // some cards of notebooks do not say how much there is
                    let memory = if g.memory.1 > 0 { self.tx("{a} de {b} GB", "{a} of {b} GB").replace("{a}", &gb(g.memory.0)).replace("{b}", &format!("{:.0}", g.memory.1 as f64 / 1_073_741_824.0)) } else { format!("{} GB", gb(g.memory.0)) };
                    l.push(Node::Row(8.0, vec![grown(text(self.tx("memória", "memory"), Face::Text, 11.5, Ink::Muted)), text(memory, Face::Mono, 12.0, Ink::Text)]));
                    l.push(pad([0.0, 0.0, 0.0, 2.0], Node::Progress(if g.memory.1 > 0 { g.memory.0 as f32 / g.memory.1 as f32 } else { 0.0 })));
                }
                titled(head(short(&g.name.replace(" Laptop GPU", ""), 24)), l)
            }
            "clips-text" => {
                let l = self.clips.iter().take(w.count("show")).enumerate().map(|(n, t)| row(Act::Copy(n), self.tx("Copiar de novo", "Copy again"), vec![grown(text(t.split_whitespace().collect::<Vec<_>>().join(" "), Face::Mono, 12.0, Ink::Text))])).collect::<Vec<_>>();
                let n = l.len();
                titled(self.head("Clipboard", self.tx("Copiados", "Copied"), if n > 1 { self.tx("{n} últimos", "last {n}").replace("{n}", &n.to_string()) } else { String::new() }), vec![self.rows(l, self.tx("O texto que você copiar aparece aqui", "The text you copy shows up here"))])
            }
            "library" => {
                let c = self.config.custom.games_of(w);
                let head = self.head("Gamepad2", self.tx("Continuar jogando", "Keep playing"), String::new());
                let picks = news.picks_of(&c);
                let games = &picks[..picks.len().min(c.many(4))];
                if games.is_empty() {
                    let none = if c.only {
                        self.tx("Fixe os jogos no DarkHub para vê-los aqui", "Pin games in DarkHub to see them here")
                    } else if !news.games.is_empty() {
                        self.tx("Todos os jogos estão escondidos", "Every game is hidden")
                    } else {
                        self.tx("Os jogos da biblioteca do DarkHub aparecem aqui", "The games of the DarkHub library show up here")
                    };
                    return titled(head, vec![self.rows(vec![], none)]);
                }
                let (across, tall) = tiles(c.size);
                titled(head, games.chunks(across).take(rows).map(|line| {
                    let mut l: Vec<_> = line.iter().map(|g| {
                        let picture = Node::Picture { key: self.game_face(g), size: [0.0, tall], round: 8.0, or: "Gamepad2" };
                        // a large one has room for its name
                        let kid = if c.size == Size::Large { Node::Col(3.0, vec![picture, Node::Text(g.name.clone(), Face::Text, 11.5, Ink::Muted, Side::Center)]) } else { picture };
                        Node::Button { act: Act::Game(g.id.clone()), tip: g.name.clone(), on: false, round: 8.0, kid: Box::new(kid) }
                    }).collect();
                    l.resize_with(across, || Node::Space(1.0));
                    Node::Even(8.0, l)
                }).collect())
            }
            "last-session" => {
                let head = |side: String| self.head("Trophy", self.tx("Última sessão", "Last session"), side);
                let Some(p) = &news.played else { return titled(head(String::new()), vec![self.rows(vec![], self.tx("Jogue pelo DarkHub para contar o tempo", "Play through DarkHub to count the time"))]) };
                let mut l = vec![text(&p.name, Face::Medium, 13.0, Ink::Text), Node::Row(8.0, vec![text(feed::time(p.seconds), Face::Mono, 26.0, Ink::Strong)])];
                if w.on("week") {
                    l.push(text(self.tx("{t} nos últimos 7 dias", "{t} in the last 7 days").replace("{t}", &feed::time(p.week)), Face::Text, 12.0, Ink::Muted));
                }
                titled(head(feed::ago(feed::now() - p.start, self.lang)), l)
            }
            _ => Node::Space(0.0),
        }
    }
    fn clock(&self, w: &Widget) -> Node<Act> {
        let zone = w.pick("zone");
        // what Windows does not say is not made up
        let t = if zone.is_empty() { Some(self.time) } else { (self.zone)(zone) };
        let half = match w.pick("hours") {
            "24" => false,
            "12" => true,
            _ => self.config.custom.half_day,
        };
        let face = match w.pick("face") {
            "text" => Face::Text,
            "mono" => Face::Mono,
            _ => Face::Display,
        };
        let ring = w.on("ring");
        let room = (w.wide() - 32.0 - if ring { 72.0 } else { 0.0 }).max(40.0);
        let hour = t.map_or_else(|| "--:--".into(), |t| hour_of(t, half, w.on("seconds").then_some(self.second)));
        let mut size = (room * 0.22).clamp(26.0, 62.0);
        let need = self.kit.wide(&hour, face, size)[0];
        if need > room {
            size *= room / need * 0.96;
        }
        let line = |s: String, f: Face, size: f32, i: Ink| -> Node<Act> { Node::Text(s, f, size, i, Side::Center) };
        let mut l = vec![];
        if let Some(c) = options::ZONES.iter().find(|z| !zone.is_empty() && z.0 == zone) {
            l.push(line(self.tx(c.1, c.2).into(), Face::Medium, 12.5, Ink::Muted));
        }
        l.push(line(hour, face, size, Ink::Strong));
        if let Some(t) = t.filter(|_| w.on("date")) {
            l.push(line(self.date_of(t, room, 13.0), Face::Text, 13.0, Ink::Muted));
        }
        let mut all = Node::Col(2.0, l);
        if ring {
            let second = self.second.min(59);
            all = Node::Row(12.0, vec![Node::Ring { of: f32::from(second) / 60.0, size: 60.0, text: format!("{second:02}"), name: String::new() }, grown(all)]);
        }
        pad([16.0, 14.0, 16.0, 14.0], all)
    }
    fn machine(&self, w: &Widget, news: &News) -> Node<Act> {
        let m = &news.machine;
        let percent = |v: f32| format!("{:.0}%", (v * 100.0).clamp(0.0, 100.0).abs());
        // what was chosen and Windows tells, each with the place of its series in the graph
        let chosen: Vec<(usize, &str, f32, Ink)> = [(0, "cpu", "CPU", Some(m.cpu), Ink::Corona), (1, "gpu", "GPU", m.gpu.as_ref().map(|g| g.busy), Ink::Iris), (2, "ram", "RAM", Some(m.ram), Ink::Ok)]
            .into_iter().filter(|x| w.on(x.1)).filter_map(|(n, _, name, v, ink)| Some((n, name, v?, ink))).collect();
        let heat = m.gpu.as_ref().and_then(|g| g.heat).filter(|_| w.on("heat"));
        let titled = w.on("title");
        let mut l = vec![];
        if titled {
            l.push(self.head("Cpu", self.tx("Este PC", "This PC"), heat.map_or(String::new(), |t| format!("GPU {t} °C"))));
        }
        if chosen.is_empty() {
            l.push(match heat {
                Some(t) => Node::Col(1.0, vec![text(format!("{t} °C"), Face::Mono, 32.0, Ink::Strong), text("GPU", Face::Text, 11.5, Ink::Muted)]),
                None if w.on("gpu") => self.rows(vec![], self.tx("O Windows não informou a placa", "Windows gave no data about the card")),
                None => self.rows(vec![], self.tx("Escolha o que mostrar", "Choose what to show")),
            });
        } else {
            match w.pick("look") {
                "bars" => l.extend(chosen.iter().map(|(_, name, v, _)| Node::Row(8.0, vec![Node::Fix(32.0, Box::new(text(*name, Face::Text, 12.0, Ink::Muted))), grown(Node::Progress(*v)), Node::Fix(36.0, Box::new(text(percent(*v), Face::Mono, 12.0, Ink::Text)))]))),
                "graph" => {
                    let mut of = vec![vec![]; 3];
                    for x in &chosen {
                        of[x.0].clone_from(&news.past[x.0]);
                    }
                    l.push(Node::Graph { tall: 64.0, of });
                    // the ink of each line, by its name
                    l.push(Node::Even(8.0, chosen.iter().map(|(_, name, v, ink)| Node::Col(1.0, vec![Node::Row(5.0, vec![Node::Fix(10.0, Box::new(Node::Dash(10.0, *ink))), text(*name, Face::Text, 11.5, Ink::Muted)]), text(percent(*v), Face::Mono, 13.0, Ink::Text)])).collect()));
                }
                _ => {
                    let n = chosen.len() as f32;
                    let size = ((w.wide() - 32.0 - 8.0 * (n - 1.0)) / n).min(76.0);
                    l.push(pad([0.0, 4.0, 0.0, 0.0], Node::Even(8.0, chosen.iter().map(|(_, name, v, _)| Node::Ring { of: *v, size, text: percent(*v), name: (*name).into() }).collect())));
                }
            }
            // without a head it still has its place
            if let Some(t) = heat.filter(|_| !titled) {
                l.push(text(format!("GPU {t} °C"), Face::Mono, 12.0, Ink::Muted));
            }
        }
        pad([16.0, 14.0, 16.0, 14.0], Node::Col(8.0, l))
    }
    fn player(&self, w: &Widget, news: &News) -> Node<Act> {
        let empty = feed::Song { title: self.tx("Nada tocando", "Nothing playing").into(), ..Default::default() };
        let s = news.song.as_ref().unwrap_or(&empty);
        let key = |p: Press, i: &'static str, tip: &str| Node::Button { act: Act::Press(p), tip: tip.into(), on: false, round: 8.0, kid: Box::new(pad([8.0; 4], Node::Icon(i, 16.0, Ink::Text))) };
        let keys = [
            key(Press::Back, "ChevronLeft", self.tx("Anterior", "Previous")),
            if s.playing { key(Press::Toggle, "Pause", self.tx("Pausar", "Pause")) } else { key(Press::Toggle, "PlayFill", self.tx("Tocar", "Play")) },
            key(Press::Next, "ChevronRight", self.tx("Próxima", "Next")),
        ];
        let mut first = vec![];
        if w.on("cover") {
            first.push(Node::Picture { key: "cover".into(), size: [46.0, 46.0], round: 8.0, or: "Music" });
        }
        first.push(grown(Node::Col(1.0, vec![text(&s.title, Face::Strong, 13.0, Ink::Strong), text(&s.artist, Face::Text, 12.0, Ink::Muted)])));
        // a narrow one has the buttons under the name
        let mut under = None;
        if w.wide() < 300.0 {
            under = Some(Node::Row(6.0, [grown(Node::Space(1.0))].into_iter().chain(keys).chain([grown(Node::Space(1.0))]).collect()));
        } else {
            first.extend(keys);
        }
        let mut l = vec![Node::Row(12.0, first)];
        l.extend(under);
        if w.on("visualizer") {
            let n = w.count("bars");
            l.push(Node::Bars { tall: 30.0, of: (0..n).map(|i| news.sound.get(i * news.sound.len().max(1) / n.max(1)).copied().unwrap_or(0.0)).collect() });
        }
        l.push(Node::Progress(if s.long > 0.0 { s.now() / s.long } else { 0.0 }));
        pad([16.0, 14.0, 16.0, 14.0], Node::Col(10.0, l))
    }

    // ------------------------------------------------------- the Start menu
    /// What it takes when there is room, with the programs in a line and the lines that the person chose.
    pub fn start_size(&self) -> [f32; 2] {
        let [across, lines] = self.config.custom.start_size().map(|x| x as f32);
        [START[0] + (across - 6.0) * ACROSS, START[1] + (lines - 4.0) * TILE]
    }
    /// Programs or answers in each line of what is shown now.
    pub fn columns(&self, w: f32) -> usize {
        if !self.typed.query.is_empty() { 1 } else if self.typed.all { if w < 480.0 { 1 } else { 2 } } else { (((w - 28.0) / ACROSS) as usize).clamp(2, self.config.custom.start_size()[0] as usize) }
    }
    pub fn lines(&self, h: f32) -> usize {
        // the search above, the line of names under it and the foot
        let room = h - 72.0 - 56.0;
        if !self.typed.query.is_empty() { (room / 46.0) as usize } else if self.typed.all { ((room - 34.0) / LINE) as usize } else { ((room - 34.0) / TILE) as usize }
    }
    /// The programs that are seen in a menu of this size.
    pub fn shown(&self, [w, h]: [f32; 2]) -> Vec<usize> {
        let n = self.lines(h) * self.columns(w);
        if !self.typed.query.is_empty() {
            self.found(h).iter().filter_map(|f| f.app).collect()
        } else if self.typed.all {
            (0..self.apps.len()).skip(self.typed.skip * self.columns(w)).take(n).collect()
        } else {
            start::first(&self.apps, &self.memory, n)
        }
    }
    /// How far the list of all of them goes down.
    pub fn deepest(&self, [w, h]: [f32; 2]) -> usize {
        self.apps.len().div_ceil(self.columns(w)).saturating_sub(self.lines(h))
    }
    fn found(&self, h: f32) -> Vec<Found> {
        start::search(&self.apps, &self.memory, &self.typed.query, self.lang, self.lines(h))
    }
    /// The end of what was typed, where the person is writing, when all of it does not fit.
    fn tail(&self, q: &str, room: f32) -> String {
        let wide = |t: &str| self.kit.wide(t, Face::Medium, 14.0)[0];
        if wide(q) <= room {
            return q.into();
        }
        q.char_indices().skip(1).map(|(n, _)| format!("…{}", &q[n..])).find(|t| wide(t) <= room).unwrap_or_default()
    }
    fn app_icon(&self, a: &App, size: f32) -> Node<Act> {
        let inner = |s: f32| match super::apps::drawing(&a.exe).filter(|_| self.config.tinted) {
            Some(d) => Node::Icon(d, s.round(), Ink::Corona),
            None => Node::Picture { key: a.face(), size: [s, s], round: 0.0, or: "AppWindow" },
        };
        if !self.config.tinted {
            return inner(size);
        }
        let m = (size * 0.2).round();
        Node::Block(Ink::Raised, size * 0.24, Box::new(pad([m; 4], inner(size - 2.0 * m))))
    }
    /// What can be chosen comes first, so that Enter takes the first one; the foot comes last.
    fn start(&self, w: f32, h: f32, hot: Lit, hits: &mut Vec<Hit<Act>>) {
        let k = &self.kit;
        self.panel([0.0, 0.0, w, h], 16.0, 1.0);
        let q = &self.typed.query;
        let caret = || -> Node<Act> { Node::Block(Ink::Corona, 0.0, Box::new(Node::Fix(1.5, Box::new(pad([0.0, 8.0, 0.0, 8.0], Node::Space(0.0)))))) };
        let typed = if q.is_empty() { vec![caret(), grown(text(self.tx("Procurar programas, ajustes e arquivos", "Look for programs, settings and files"), Face::Text, 14.0, Ink::Muted))] } else { vec![text(self.tail(q, w - 96.0), Face::Medium, 14.0, Ink::Strong), caret()] };
        let field = Node::Block(Ink::Raised, 10.0, Box::new(pad([14.0, 0.0, 14.0, 0.0], Node::Row(10.0, vec![Node::Icon("Search", 16.0, Ink::Muted), grown(Node::Row(2.0, typed))]))));
        k.put(&field, [16.0, 16.0, w - 16.0, 56.0], &[], &mut vec![]);
        let (top, foot) = (72.0, h - 56.0);
        if q.is_empty() {
            let all = self.typed.all;
            let name = if all { self.tx("Todos os programas", "All programs") } else { self.tx("Fixos e mais usados", "Pinned and most used") };
            let other = if all { ("ChevronLeft", self.tx("Voltar", "Back")) } else { ("ChevronRight", self.tx("Todos os programas", "All programs")) };
            let mut to = vec![text(other.1, Face::Medium, 12.5, Ink::Text), Node::Icon(other.0, 13.0, Ink::Muted)];
            if all {
                to.reverse(); // the arrow is on the side it points to
            }
            let side = button(Act::AllApps(!all), "", false, pad(if all { [8.0, 5.0, 10.0, 5.0] } else { [10.0, 5.0, 8.0, 5.0] }, Node::Row(5.0, to)));
            k.put(&Node::Row(8.0, vec![grown(text(name, Face::Strong, 13.0, Ink::Strong)), side]), [22.0, top, w - 18.0, top + 28.0], hot, hits);
            let mut y = top + 34.0;
            let l = self.shown([w, h]);
            if self.apps.is_empty() {
                k.text(self.tx("Lendo os programas deste PC", "Reading the programs of this PC"), Face::Text, 13.0, k.ink(Ink::Muted), [0.0, y + 60.0, w, h], Side::Center);
            }
            let columns = self.columns(w);
            for r in l.chunks(columns) {
                let tall = if all { LINE } else { TILE };
                let mut row: Vec<_> = r.iter().map(|n| {
                    let a = &self.apps[*n];
                    let kid = if all {
                        pad([10.0, 6.0, 10.0, 6.0], Node::Row(12.0, vec![self.app_icon(a, 28.0), grown(text(&a.name, Face::Text, 13.0, Ink::Text))]))
                    } else {
                        let room = (w - 28.0 - 4.0 * (columns as f32 - 1.0)) / columns as f32 - 8.0;
                        let name = two(&a.name, |t| k.wide(t, Face::Text, 12.0)[0] <= room).into_iter().map(|t| Node::Text(t, Face::Text, 12.0, Ink::Text, Side::Center)).collect();
                        pad([4.0, 9.0, 4.0, 0.0], Node::Col(6.0, vec![Node::Row(0.0, vec![grown(Node::Space(0.0)), self.app_icon(a, 40.0), grown(Node::Space(0.0))]), Node::Col(0.0, name)]))
                    };
                    Node::Button { act: Act::Launch(a.id.clone()), tip: a.name.clone(), on: false, round: 10.0, kid: Box::new(kid) }
                }).collect();
                while row.len() < columns {
                    row.push(Node::Space(0.0));
                }
                k.put(&Node::Even(4.0, row), [14.0, y, w - 14.0, y + tall - 2.0], hot, hits);
                y += tall;
            }
            let deep = self.deepest([w, h]);
            if all && deep > 0 {
                let (from, room) = (top + 34.0, foot - top - 40.0);
                let part = (self.lines(h) as f32 / self.apps.len().div_ceil(columns) as f32).max(0.08) * room;
                let at = from + (room - part) * self.typed.skip.min(deep) as f32 / deep as f32;
                k.fill([w - 8.0, at, w - 5.0, at + part], 1.5, k.ink(Ink::Line), 1.0);
            }
        } else {
            let mut y = top;
            for f in self.found(h) {
                let face = match f.app {
                    Some(n) => self.app_icon(&self.apps[n], 30.0),
                    None => Node::Block(Ink::Raised, 7.0, Box::new(pad([7.0; 4], Node::Icon(f.icon, 16.0, Ink::Muted)))),
                };
                let row = button(f.act, "", false, pad([10.0, 7.0, 14.0, 7.0], Node::Row(12.0, vec![face, grown(text(f.name, Face::Medium, 13.5, Ink::Text)), text(f.kind, Face::Text, 12.0, Ink::Muted)])));
                k.put(&row, [14.0, y, w - 14.0, y + 44.0], hot, hits);
                y += 46.0;
            }
        }
        k.fill([1.0, foot, w - 1.0, foot + 1.0], 0.0, k.ink(Ink::Line), 0.7);
        let key = |act: Act, i: &'static str, tip: &str| button(act, tip, false, pad([10.0; 4], Node::Icon(i, 16.0, Ink::Text)));
        let me = button(Act::Open("ms-settings:yourinfo".into(), String::new()), self.tx("Sua conta", "Your account"), false, pad([10.0, 8.0, 12.0, 8.0], Node::Row(9.0, vec![Node::Icon("User", 16.0, Ink::Muted), text(&self.user, Face::Medium, 13.0, Ink::Text)])));
        // a long name gives way to the buttons
        let mut l = vec![grown(Node::Row(0.0, vec![me, grown(Node::Space(0.0))]))];
        l.push(key(Act::Hub, "DarkHubMark", "DarkHub"));
        l.push(key(Act::Open("shell:Personal".into(), String::new()), "FileText", self.tx("Documentos", "Documents")));
        l.push(key(Act::Open("shell:Downloads".into(), String::new()), "Download", self.tx("Downloads", "Downloads")));
        l.push(key(Act::Open("ms-settings:".into(), String::new()), "Settings", self.tx("Configurações", "Settings")));
        l.push(key(Act::Energy, "Power", self.tx("Energia", "Power")));
        k.put(&Node::Row(2.0, l), [12.0, foot + 1.0, w - 12.0, h], hot, hits);
    }

    // --------------------------------------------------------------- menus
    pub fn popped(&self, room: [f32; 2]) -> Option<Node<Act>> {
        Some(match self.pop.as_ref()? {
            Pop::Start => return None,
            Pop::Menu(l) => self.menu(l, 0, room),
            Pop::Tray => {
                let l: Vec<_> = self.icons.iter().filter(|i| !i.hidden).collect();
                if l.is_empty() {
                    return Some(pad([16.0, 12.0, 16.0, 12.0], text(self.tx("Nenhum programa perto do relógio", "No program near the clock"), Face::Text, 12.5, Ink::Muted)));
                }
                pad([8.0; 4], Node::Col(2.0, l.chunks(5).map(|r| Node::Row(2.0, r.iter().map(|i| button(Act::Icon(i.owner, i.id), &i.tip, false, pad([10.0; 4], Node::Picture { key: format!("tray:{}", i.stamp), size: [18.0, 18.0], round: 0.0, or: "AppWindow" }))).collect())).collect()))
            }
            Pop::Windows(l, 0) => {
                let line = |(h, t): &(isize, String)| Node::Button { act: Act::Window(*h), tip: String::new(), on: false, round: 7.0, kid: Box::new(pad([10.0, 4.0, 4.0, 4.0], Node::Row(8.0, vec![grown(text(t, Face::Text, 12.5, Ink::Text)), button(Act::Shut(*h), "", false, pad([6.0; 4], Node::Icon("X", 11.0, Ink::Muted)))]))) };
                let tall = l.first().map_or(31.0, |x| self.kit.size(&line(x), 380.0)[1]);
                let fits = ((room[1] - 15.5) / tall) as usize;
                let seen = if l.len() > fits { fits.saturating_sub(1).max(1) } else { l.len() };
                let mut all: Vec<_> = l[..seen].iter().map(line).collect();
                if seen < l.len() {
                    all.push(pad([10.0, 6.0, 10.0, 0.0], text(self.tx("e mais {n}", "and {n} more").replace("{n}", &(l.len() - seen).to_string()), Face::Text, 12.0, Ink::Muted)));
                }
                pad([8.0; 4], Node::Fix(380.0_f32.min(room[0] - 16.0), Box::new(Node::Col(0.0, all))))
            }
            Pop::Windows(l, across) => pad([8.0; 4], Node::Col(8.0, l.chunks(*across).map(|r| Node::Row(8.0, r.iter().map(|(h, t)| {
                let title = Node::Row(4.0, vec![grown(text(t, Face::Text, 12.0, Ink::Text)), button(Act::Shut(*h), "", false, pad([5.0; 4], Node::Icon("X", 11.0, Ink::Muted)))]);
                Node::Button { act: Act::Window(*h), tip: String::new(), on: false, round: 9.0, kid: Box::new(pad([6.0; 4], Node::Fix(THUMB[0], Box::new(Node::Col(4.0, vec![title, Node::Picture { key: String::new(), size: THUMB, round: 4.0, or: "AppWindow" }]))))) }
            }).collect())).collect())),
        })
    }
    /// How a menu is drawn in the room there is for it: the space over and under each line, in how many columns, and its size.
    /// The first way that fits: with lines closer to each other, and then with more columns. No line is ever left out.
    fn shape(&self, l: &[Item], [w, h]: [f32; 2]) -> (f32, usize, [f32; 2]) {
        let wide = |s: &str, size| if s.is_empty() { [0.0; 2] } else { self.kit.wide(s, Face::Text, size) };
        let one = l.iter().map(|i| wide(&i.text, 13.0)[0] + if i.hint.is_empty() { 0.0 } else { wide(i.hint, 11.5)[0] + 22.0 } + if matches!(i.act, Some(Act::Sub(_))) { 27.0 } else { 0.0 }).fold(120.0, f32::max).min(420.0) + 62.0;
        // names in other letters are taller
        let size: Vec<f32> = l.iter().map(|i| wide(&i.text, 13.0)[1]).collect();
        let tall = |y: f32, columns: usize| 12.0 + parts(&size, columns, |s| *s == 0.0).iter().map(|c| c.iter().map(|s| if *s == 0.0 { 1.0 + 2.0 * rule(y) } else { s.max(15.0) + 2.0 * y } + 1.0).sum::<f32>() - 1.0).fold(0.0, f32::max);
        let ways = [(7.0, 1), (5.5, 1), (4.0, 1), (6.0, 2), (4.0, 2), (6.0, 3), (4.0, 3), (4.0, 4), (2.0, 4)];
        let (y, columns) = ways.into_iter().find(|(y, c)| tall(*y, *c) <= h + 0.01).unwrap_or(ways[8]);
        (y, columns, [(one * columns as f32).min(w).ceil(), tall(y, columns).ceil()])
    }
    /// `level`: how many menus are before this one.
    fn menu(&self, l: &[Item], level: usize, room: [f32; 2]) -> Node<Act> {
        let (y, columns, _) = self.shape(l, room);
        let column = |l: &[Item]| Node::Col(1.0, l.iter().map(|i| {
            if i.text.is_empty() {
                return pad([8.0, rule(y), 8.0, rule(y)], Node::Rule);
            }
            let ink = if i.act.is_some() { Ink::Text } else { Ink::Muted };
            let mut row = vec![
                match &i.face {
                    Some(f) => Node::Picture { key: f.clone(), size: [15.0, 15.0], round: 0.0, or: "AppWindow" },
                    None if i.icon.is_empty() => Node::Fix(15.0, Box::new(Node::Space(1.0))),
                    None => Node::Icon(i.icon, 15.0, Ink::Muted),
                },
                grown(text(&i.text, Face::Text, 13.0, ink)),
            ];
            if !i.hint.is_empty() {
                row.push(text(i.hint, Face::Text, 11.5, Ink::Muted));
            }
            let mut open = false;
            if let Some(Act::Sub(key)) = &i.act {
                row.push(Node::Icon("ChevronRight", 13.0, Ink::Muted));
                open = self.subs.get(level) == Some(key);
            }
            let line = pad([10.0, y, 10.0, y], Node::Row(10.0, row));
            match &i.act {
                Some(a) => button(a.clone(), "", open, line),
                None => line,
            }
        }).collect());
        pad([6.0; 4], Node::Even(0.0, parts(l, columns, |i| i.text.is_empty()).into_iter().map(column).collect()))
    }
    pub fn sub_size(&self, key: &str, room: [f32; 2]) -> [f32; 2] {
        self.shape(&self.kids(key), room).2
    }
    /// The menu of the desktop: what the one of Windows has, and what is ours.
    pub fn desk_items(&self, paste: bool, code: bool, hub: bool) -> Vec<Item> {
        let line = Item::default;
        let i = |icon, pt, en, act| Item::from((icon, self.tx(pt, en).to_string(), act));
        let sub = |s: &str| Act::Sub(s.into());
        let set = |l: &mut Vec<Item>| {
            l.push(i("Edit3", "Editar área de trabalho", "Edit the desktop", Act::Edit));
            if self.config.widgets && self.theme.profiles.len() > 1 {
                l.push(i("LayoutTemplate", "Conjunto de widgets", "Set of widgets", sub("sets")));
            }
        };
        let own = i("Palette", "Personalizar", "Personalize", if hub { Act::Order("page.desk".into()) } else { Act::Open("ms-settings:personalization".into(), String::new()) });
        let more = i("MoreHorizontal", "Mais opções", "More options", sub("more"));
        let paste = Item { hint: "Ctrl+V", act: paste.then_some(Act::Desk(Do::Paste)), ..i("Clipboard", "Colar", "Paste", Act::Bars) };
        let mode = self.profile().map_or("", |p| p.id.as_str());
        // the set of the games has a menu of its own
        if mode == "play" && self.config.widgets && hub {
            let mut l = vec![
                i("Rocket", "Abrir otimizado", "Open optimized", sub("boost")),
                i("Gamepad2", "Abrir sem mudar nada", "Open as it is", sub("plain")),
                i("SlidersHorizontal", "Ligar junto com o jogo", "Turn on with the game", sub("with")),
                line(),
                i("Zap", "Ligar ou desligar agora", "Turn on or off now", sub("now")),
                i("LibraryBig", "Biblioteca de jogos", "Game library", Act::Order("page.library".into())),
                i("Activity", "Monitor do PC", "PC monitor", Act::Order("page.monitor".into())),
                line(),
                i("LayoutGrid", "Exibir", "View", sub("view")),
                i("ArrowDownUp", "Classificar por", "Sort by", sub("sort")),
                i("FolderPlus", "Novo", "New", sub("new")),
                paste,
                line(),
            ];
            set(&mut l);
            l.extend([own, more]);
            return l;
        }
        let mut l = vec![
            i("LayoutGrid", "Exibir", "View", sub("view")),
            i("ArrowDownUp", "Classificar por", "Sort by", sub("sort")),
            Item { hint: "F5", ..i("RefreshCw", "Atualizar", "Refresh", Act::Desk(Do::Refresh)) },
            line(),
            i("FolderPlus", "Novo", "New", sub("new")),
            paste,
            Item { hint: "Ctrl+Z", ..i("Undo2", "Desfazer", "Undo", Act::Desk(Do::Undo)) },
            line(),
            i("Terminal", "Abrir no Terminal", "Open in Terminal", Act::Here(false)),
        ];
        if code {
            l.push(i("Code", "Abrir com o VS Code", "Open with VS Code", Act::Here(true)));
        }
        l.extend([i("FolderOpen", "Abrir como pasta", "Open as a folder", Act::Open("shell:Desktop".into(), String::new())), line(), i("Monitor", "Configurações de exibição", "Display settings", Act::Open("ms-settings:display".into(), String::new()))]);
        if mode == "code" && self.config.widgets {
            l.insert(0, i("Route", "Abrir projeto", "Open a project", sub("repos")));
            l.insert(1, line());
        }
        set(&mut l);
        l.extend([own, line(), more]);
        l
    }
    /// What the right button offers on the parts of the bar: what Windows has for each, and the page of DarkHub about it.
    pub fn spot_items(&self, a: &Act, hub: bool) -> Option<Vec<Item>> {
        let i = |icon, pt, en, act| Item::from((icon, self.tx(pt, en).to_string(), act));
        let set = |icon, pt, en, page: &str| i(icon, pt, en, Act::Open(format!("ms-settings:{page}"), String::new()));
        let panel = |icon, pt, en, file: &str| i(icon, pt, en, Act::Open("control.exe".into(), file.into()));
        let (mut l, page) = match a {
            Act::Volume => {
                let mute = if self.pc.mute { i("Volume", "Ligar o som", "Unmute", Act::Volume) } else { i("Volume", "Silenciar", "Mute", Act::Volume) };
                let l = vec![
                    mute,
                    set("SlidersHorizontal", "Mixer de volume", "Volume mixer", "apps-volume"),
                    Item::default(),
                    set("Settings", "Configurações de som", "Sound settings", "sound"),
                    panel("Headphones", "Dispositivos de reprodução", "Playback devices", "mmsys.cpl,,0"),
                    panel("Mic", "Dispositivos de gravação", "Recording devices", "mmsys.cpl,,1"),
                    panel("Bell", "Sons do Windows", "Windows sounds", "mmsys.cpl,,2"),
                ];
                (l, Some(("Som no DarkHub", "Sound in DarkHub", "sound")))
            }
            Act::Quick => {
                let mut l = vec![i("SlidersHorizontal", "Ajustes rápidos", "Quick settings", Act::Quick), Item::default(), set("Settings", "Configurações de rede e Internet", "Network and internet settings", "network-status")];
                if self.pc.net == 2 {
                    l.push(set("Wifi", "Redes Wi-Fi", "Wi-Fi networks", "network-wifi"));
                }
                l.extend([
                    panel("Plug", "Adaptadores de rede", "Network adapters", "ncpa.cpl"),
                    set("Lock", "VPN", "VPN", "network-vpn"),
                    set("Wrench", "Solucionar problemas", "Troubleshoot", "troubleshoot"),
                ]);
                (l, Some(("Rede no DarkHub", "Network in DarkHub", "networktools")))
            }
            Act::Charge => (vec![
                i("SlidersHorizontal", "Ajustes rápidos", "Quick settings", Act::Quick),
                Item::default(),
                set("Battery", "Energia e bateria", "Power and battery", "powersleep"),
                panel("Zap", "Planos de energia", "Power plans", "powercfg.cpl"),
            ], None),
            Act::Bell => (vec![
                i("Calendar", "Avisos e calendário", "Notifications and calendar", Act::Bell),
                Item::default(),
                set("Clock", "Ajustar data e hora", "Adjust date and time", "dateandtime"),
                set("Languages", "Formato de data e hora", "Date and time format", "regionformatting"),
                panel("Globe", "Relógios de outros fusos", "Clocks of other time zones", "timedate.cpl,,1"),
                set("Bell", "Configurações de avisos", "Notification settings", "notifications"),
            ], Some(("Relógio e barra no DarkHub", "Clock and bar in DarkHub", "desk"))),
            _ => return None,
        };
        if let Some((pt, en, page)) = page.filter(|_| hub) {
            l.extend([Item::default(), i("DarkHubMark", pt, en, Act::Order(format!("page.{page}")))]);
        }
        Some(l)
    }
    /// The lines of a menu that opens out of another one: `view`, `new`, `more/3`…
    pub fn kids(&self, key: &str) -> Vec<Item> {
        let line = Item::default;
        let i = |on: bool, pt, en, a| Item::from((if on { "Check" } else { "" }, self.tx(pt, en).to_string(), Act::Desk(a)));
        let k = &self.desk.look;
        let mut way = key.split('/');
        let first = way.next().unwrap_or_default();
        match first {
            "view" => {
                let size = |n: usize, pt, en| i(desktop::SIZES.iter().min_by_key(|s| (**s - k.size).abs()) == Some(&desktop::SIZES[n]), pt, en, Do::Size(desktop::SIZES[n]));
                vec![
                    size(0, "Ícones grandes", "Large icons"), size(1, "Ícones médios", "Medium icons"), size(2, "Ícones pequenos", "Small icons"), line(),
                    i(k.auto, "Organizar automaticamente", "Auto arrange", Do::Auto), i(k.grid, "Alinhar à grade", "Align to grid", Do::Grid), line(),
                    i(self.desk.shown, "Mostrar os ícones", "Show the icons", Do::Icons), i(self.config.widgets, "Mostrar os widgets", "Show the widgets", Do::Widgets),
                ]
            }
            "sort" => vec![
                i(k.sort == Some(0), "Nome", "Name", Do::Sort(0)), i(k.sort == Some(1), "Tamanho", "Size", Do::Sort(1)), i(k.sort == Some(2), "Tipo", "Type", Do::Sort(2)),
                i(k.sort == Some(3), "Data", "Date", Do::Sort(3)), line(), i(k.down, "Ordem decrescente", "Descending", Do::Down),
            ],
            "sets" => {
                let now = self.profile().map(|p| p.id.clone());
                self.theme.profiles.iter().enumerate().map(|(n, p)| Item::from((if now.as_ref() == Some(&p.id) { "Check" } else { "" }, Theme::said(&p.name, if self.lang == Lang::Pt { "pt-BR" } else { "en-US" }).to_string(), Act::Profile(n)))).collect()
            }
            "boost" | "plain" => {
                let l: Vec<Item> = self.games.iter().map(|g| Item { icon: "Gamepad2", face: Some(g.face.clone()).filter(|f| self.kit.pictures.borrow().contains_key(f)), text: g.name.clone(), hint: "", act: Some(if first == "boost" { Act::Boost(g.id.clone()) } else { Act::Game(g.id.clone()) }) }).collect();
                if l.is_empty() { vec![Item::from(("LibraryBig", self.tx("Escolher jogos na biblioteca", "Choose games in the library").to_string(), Act::Order("page.library".into())))] } else { l }
            }
            "with" => {
                let p = &self.config.play;
                let w = |on: bool, pt, en, a| Item::from((if on { "Check" } else { "" }, self.tx(pt, en).to_string(), Act::With(a)));
                let mut l = vec![
                    w(p.windows, "Preparar o Windows (energia, prioridade, GPU)", "Prepare Windows (power, priority, GPU)", With::Windows), w(p.latency, "Ultra Low Latency", "Ultra Low Latency", With::Latency),
                    w(p.overlay, "Overlay com FPS e temperaturas", "Overlay with FPS and temperatures", With::Overlay), w(p.clips, "Guardar os últimos minutos em clipe", "Keep the last minutes as a clip", With::Clips), line(),
                    w(p.fps == 0, "Sem limite de FPS", "No FPS limit", With::Fps(0)),
                ];
                l.extend(LIMITS.iter().map(|f| Item::from((if p.fps == *f { "Check" } else { "" }, format!("{} {f} FPS", self.tx("Travar em", "Lock at")), Act::With(With::Fps(*f))))));
                l
            }
            "now" => [("overlay", "Overlay com FPS e temperaturas", "Overlay with FPS and temperatures"), ("darkpacer", "Limite de FPS do DarkPacer", "FPS limit of DarkPacer"), ("ultra-latency", "Ultra Low Latency", "Ultra Low Latency"), ("clips", "Clipe dos últimos minutos", "Clip of the last minutes")]
                .into_iter().map(|(id, pt, en)| Item::from((if self.desk.hub.iter().any(|h| h == id) { "Check" } else { "" }, self.tx(pt, en).to_string(), Act::Order(format!("flip.{id}"))))).collect(),
            "repos" => {
                let l: Vec<Item> = self.repos.iter().map(|(name, dir)| Item::from(("Route", name.clone(), Act::Repo(dir.clone())))).collect();
                if l.is_empty() { vec![Item { act: None, ..i(false, "Nenhum projeto com Git encontrado", "No project with Git was found", Do::Refresh) }] } else { l }
            }
            _ => {
                let own = first == "new" && way.clone().next().is_none();
                let Some((new, more)) = &self.desk.theirs else {
                    if own {
                        return vec![Item { icon: "Folder", ..i(false, "Pasta", "Folder", Do::New(false)) }, Item { icon: "FileText", ..i(false, "Documento de texto", "Text document", Do::New(true)) }];
                    }
                    return vec![Item { act: None, ..i(false, "Lendo o que os programas oferecem…", "Reading what programs offer…", Do::Refresh) }, line(), self.last()];
                };
                let mut l = if first == "new" { new } else { more };
                for n in way {
                    let Some(e) = n.parse::<usize>().ok().and_then(|n| l.get(n)) else { return vec![] };
                    l = &e.kids;
                }
                let mut r: Vec<Item> = l.iter().enumerate().map(|(n, e)| Item {
                    icon: if e.on { "Check" } else if e.verb.eq_ignore_ascii_case("NewFolder") { "Folder" } else if own && !e.text.is_empty() { "FileText" } else { "" },
                    face: e.px.as_ref().filter(|_| !e.on).map(|_| format!("menu:{}", e.id)),
                    text: e.text.clone(),
                    hint: "",
                    act: (!e.off).then(|| if e.kids.is_empty() { Act::Desk(Do::Program(e.id)) } else { Act::Sub(format!("{key}/{n}")) }),
                }).collect();
                if key == "more" {
                    if !r.is_empty() {
                        r.push(line());
                    }
                    r.push(self.last());
                }
                r
            }
        }
    }
    fn last(&self) -> Item {
        Item { hint: "Shift", ..("AppWindow", self.tx("Menu do Windows", "Menu of Windows").to_string(), Act::Desk(Do::Theirs)).into() }
    }
    /// `room`: what there is for it.
    pub fn pop_size(&self, room: [f32; 2]) -> [f32; 2] {
        match &self.pop {
            Some(Pop::Start) => {
                let [w, h] = self.start_size();
                [w.min(room[0]), h.min(room[1])]
            }
            Some(Pop::Menu(l)) => self.shape(l, room).2,
            _ => self.popped(room).map_or([10.0, 10.0], |n| self.kit.size(&n, room[0]).map(f32::ceil)),
        }
    }
    /// The programs that did not fit, for the button in their place.
    pub fn more_items(&self, keys: &[String]) -> Vec<Item> {
        keys.iter().filter_map(|k| self.tile(k)).map(|t| Item {
            icon: self.drawn(t).unwrap_or("AppWindow"),
            face: Some(t.key.clone()).filter(|k| self.drawn(t).is_none() && self.kit.pictures.borrow().contains_key(k)),
            text: t.name.clone(),
            hint: "",
            act: Some(Act::App(t.key.clone())),
        }).collect()
    }
}
/// The lines of a menu in columns. No column begins or ends with what is between two groups.
fn parts<T>(l: &[T], columns: usize, line: impl Fn(&T) -> bool) -> Vec<&[T]> {
    l.chunks(l.len().div_ceil(columns).max(1)).map(|c| {
        let from = c.iter().position(|x| !line(x)).filter(|_| columns > 1).unwrap_or(0);
        let to = c.iter().rposition(|x| !line(x)).filter(|_| columns > 1).map_or(c.len(), |n| n + 1);
        &c[from..to]
    }).collect()
}
/// The space over and under what is between two groups of a menu.
fn rule(y: f32) -> f32 {
    (y - 3.0).max(1.0)
}
pub fn player(w: &Widget) -> bool {
    w.name() == "player"
}
/// The drawings that a theme may ask for by name.
fn drawing(name: &str) -> &'static str {
    desk_model::sections::ICONS.into_iter().find(|n| *n == name).unwrap_or("Star")
}

/// The hour of the pictures, and of the clocks of other places in them: made up, never the ones of this PC.
const SAMPLE: Time = Time { year: 2026, month: 12, week: 2, day: 29, hour: 11, minute: 3 };
fn pretend(zone: &str) -> Option<Time> {
    // (the ones of the pictures are right, seen from Brasília)
    let n = match zone {
        "GMT Standard Time" => 3,
        "Tokyo Standard Time" => 12,
        _ => options::ZONES.iter().position(|z| z.0 == zone)? as u16,
    };
    Some(Time { hour: (SAMPLE.hour + n) % 24, ..SAMPLE })
}
/// A desktop of nobody, for the pictures.
pub fn sample(kit: Kit, theme: Theme, mut config: Config, lang: Lang) -> View {
    config.widgets = true;
    config.tinted = true;
    let clips = ["cargo test --workspace", "oklch(0.925 0.029 88)", "https://docs.rs/windows"].map(String::from).into();
    View { kit, theme, config, lang, memory: Memory { lyrics: Some(true), ..Default::default() }, tiles: vec![], front: None, pc: Pc { sound: true, volume: 0.42, net: 1, bin: true, ..Default::default() }, time: SAMPLE, second: 42, zone: pretend, clips, names: HashMap::new(), lost: Default::default(), calls: Default::default(), wave: Wave::default(), pop: None, switch: None, subs: vec![], desk: Default::default(), games: vec![], repos: vec![], icons: vec![], tip: String::new(), aside: 0.0, apps: start::sample(), typed: Typed::default(), user: "Eclipse".into(), screens: vec![], editor: None }
}
pub fn sample_news() -> News {
    let r = |name: &str, branch: &str, changed, ahead| feed::Repo { name: name.into(), branch: branch.into(), changed: Some(changed), ahead, ..Default::default() };
    let g = |name: &str| feed::Game { name: name.into(), open: ("x".into(), String::new()), ..Default::default() };
    News {
        machine: feed::Machine { cpu: 0.23, ram: 0.54, gpu: Some(feed::Card { name: "GeForce RTX 5060".into(), busy: 0.08, memory: (2_400_000_000, 8_589_934_592), heat: Some(61), fan: Some(1240), power: Some(18) }) },
        ports: vec![("node".into(), 5173), ("postgres".into(), 5432), ("python".into(), 8080)],
        repos: vec![r("darkhub-suite", "rust", 2, 0), r("rizetune", "main", 0, 0), r("meu-jogo", "feat/mapa", 1, 3)],
        games: vec![g("Hades"), g("Rust"), g("Terraria")],
        picks: vec![g("Hades"), g("Rust"), g("Terraria")],
        played: Some(feed::Played { name: "Hades".into(), start: feed::now() - 90_000_000, seconds: 6300, week: 31_000 }),
        song: Some(feed::Song { title: "Linha por linha".into(), artist: "Música de exemplo".into(), playing: true, at: 52.0, long: 186.0, words: vec![(50.0, "Um anel de luz no vidro da janela".into()), (56.0, "Compila a noite, linha por linha".into())], ..Default::default() }),
        cover: None,
        shelves: vec![],
        // a minute of each, for the graphs
        past: [(0.23, 0.17, 0.3), (0.08, 0.06, 1.1), (0.54, 0.02, 0.5)].map(|(at, by, step): (f32, f32, f32)| (0..60).map(|i| (at + by * ((i as f32 - 59.0) * step).sin()).clamp(0.0, 1.0)).collect::<Vec<f32>>()),
        pc: (1, true),
        sound: (0..48).map(|i| 0.25 + 0.5 * ((i as f32 * 0.7).sin() * (i as f32 * 0.23).cos()).abs() * (1.0 - i as f32 / 70.0)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{beside, nearest, out_of, room, steps};
    use super::*;
    use desk_model::custom::Custom;

    /// Monitors of today, in pixels and scale: what Windows lets a person choose on each.
    const SCREENS: [([i32; 2], f32); 12] = [([2560, 1440], 1.0), ([2560, 1440], 1.5), ([1080, 1920], 1.0), ([1080, 1920], 1.25), ([1080, 1920], 2.0), ([1366, 768], 1.0), ([1366, 768], 1.5), ([1280, 720], 1.0), ([1280, 720], 1.5), ([1280, 720], 2.0), ([3440, 1440], 1.0), ([3840, 2160], 2.0)];
    fn view() -> View {
        let text = include_str!("../../../themes/pokeralho.eclipse/darkhub-theme.json");
        let theme = Theme::read(text).unwrap();
        let mut v = sample(Kit::new(&theme).unwrap(), theme, Config::default(), Lang::Pt);
        v.memory.pins = Some((0..7).map(|n| Pin { key: format!("p{n}"), target: format!("p{n}"), exe: format!(r"C:\p{n}.exe") }).collect());
        open(&mut v, 3);
        v
    }
    /// With this many programs open; the first ones are of the dock.
    fn open(v: &mut View, n: isize) {
        let l: Vec<Win> = (0..n).map(|n| Win { h: n + 1, key: format!("p{n}"), exe: format!(r"C:\p{n}.exe"), title: format!("janela {n}") }).collect();
        v.make_tiles(&l);
    }
    fn screen([w, h]: [i32; 2]) -> Monitor {
        Monitor { at: [0, 0, w, h], work: [0, 0, w, h], main: true, id: 0 }
    }
    fn inside(b: [i32; 4], m: [i32; 4]) -> bool {
        b[0] >= m[0] && b[1] >= m[1] && b[2] <= m[2] && b[3] <= m[3] && b[2] > b[0] && b[3] > b[1]
    }
    fn touch(a: [i32; 4], b: [i32; 4]) -> bool {
        a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
    }
    /// Draws it and gives what can be clicked, all of it inside.
    fn hits(v: &View, p: &Part, at: [i32; 4], k: f32, news: &News) -> Vec<Hit<Act>> {
        let c = v.kit.g.canvas([8, 8]).unwrap();
        let [w, h] = [(at[2] - at[0]) as f32 / k, (at[3] - at[1]) as f32 / k];
        let mut l = vec![];
        v.kit.on(&c, k, true, |_| l = v.paint(p, [w, h], news, &[])).unwrap();
        for x in &l {
            assert!(x.at[0] >= -0.6 && x.at[1] >= -0.6 && x.at[2] <= w + 0.6 && x.at[3] <= h + 0.6 && x.at[2] > x.at[0], "{p:?} {:?} {:?} in {w} {h}", x.act, x.at);
        }
        l
    }
    #[test]
    fn a_long_name_takes_two_lines() {
        let two = |n: &str| super::two(n, |t| t.chars().count() <= 12);
        assert_eq!(two("Paint"), ["Paint"]);
        assert_eq!(two("Bloco de notas do João"), ["Bloco de", "notas do João"]);
        assert_eq!(two("Configurações avançadas"), ["Configurações avançadas"], "the first word alone does not fit");
        assert_eq!(two("DarkHub Files"), ["DarkHub", "Files"]);
    }
    #[test]
    fn every_drawing_of_the_menus_is_there() {
        // an icon that is not there is only an empty place, and nobody would say so
        let all: std::collections::HashMap<String, String> = serde_json::from_str(include_str!("../../../../core/assets/icons.json")).unwrap();
        let me = include_str!("view.rs");
        let part = |from, to| &me[me.find(from).unwrap()..me.find(to).unwrap()];
        let menus = [part("pub fn app_items", "pub fn make_tiles"), part("pub fn desk_items", "fn last(&self)")].concat();
        let mut seen = 0;
        for l in [" i(\"", "from((\"", "icon: \"", "set(\"", "panel(\""].iter().flat_map(|k| menus.split(k).skip(1)) {
            let n = l.split('"').next().unwrap();
            assert!(n.is_empty() || all.contains_key(n), "{n}");
            seen += 1;
        }
        assert!(seen > 20);
    }

    #[test]
    fn everything_has_a_place_of_its_own_on_every_monitor() {
        let mut v = view();
        let mut news = sample_news();
        let big = Custom { bar_size: 1.5, dock_size: 1.4, widget_size: 1.4, ring: 1.5, ..Default::default() };
        let small = Custom { bar_size: 0.8, dock_size: 0.65, widget_size: 0.8, ring: 0.6, place: Some([0.9, 0.9]), ..Default::default() };
        for (custom, bars, count) in [(Custom::default(), Layout::Theme, 3), (Custom::default(), Layout::Single, 60), (big.clone(), Layout::Theme, 60), (big, Layout::Single, 9), (small.clone(), Layout::Dock, 60), (small, Layout::Theme, 0), (Custom { bar_center: true, bar_top: true, dock_all: true, half_day: true, hide: vec!["media".into(), "volume".into()], place: Some([0.1, 0.1]), ..Default::default() }, Layout::Single, 60)] {
            (v.config.custom, v.config.bars) = (custom, bars);
            v.theme = Theme::read(include_str!("../../../themes/pokeralho.eclipse/darkhub-theme.json")).unwrap();
            v.config.custom.theme(&mut v.theme);
            open(&mut v, count);
            for id in ["code", "play", "calm"] {
                v.memory.profile = id.into();
                for (size, k) in SCREENS {
                    let m = screen(size);
                    let all = v.place(&m, k, &news);
                    let what = format!("{id} {bars:?} {count} {size:?} {k}");
                    for (p, at, k) in &all {
                        assert!(inside(*at, m.at), "{what} {p:?} {at:?}");
                        let l = hits(&v, p, *at, *k, &news);
                        // the buttons of a bar are beside each other
                        for (n, a) in l.iter().enumerate().filter(|_| matches!(p, Part::Bar(_))) {
                            assert!(l[n + 1..].iter().all(|b| a.at[2] <= b.at[0] + 0.6 || a.at[0] >= b.at[2] - 0.6), "{what} {:?} over another", a.act);
                        }
                    }
                    let own: Vec<_> = all.iter().filter(|x| matches!(x.0, Part::Widget(_) | Part::Words | Part::Bar(_))).collect();
                    for (n, a) in own.iter().enumerate() {
                        assert!(own[n + 1..].iter().all(|b| !touch(a.1, b.1)), "{what} {:?} over another", a.0);
                    }
                    // a program is on the bar, on the dock or behind the button of the ones that did not fit
                    let mut seen: Vec<String> = all.iter().filter(|x| matches!(x.0, Part::Bar(_) | Part::Dock(_))).flat_map(|(p, at, k)| hits(&v, p, *at, *k, &news)).flat_map(|h| match h.act { Act::App(k) => vec![k], Act::More(l) => l, _ => vec![] }).collect();
                    seen.sort();
                    let mut want: Vec<String> = v.tiles.iter().map(|t| t.key.clone()).collect();
                    want.sort();
                    assert_eq!(seen, want, "{what}");
                }
            }
        }
        // the player is there whenever something plays, and only then
        v.memory.profile = "code".into();
        let playing = |v: &View, news: &News| v.place(&screen([1280, 720]), 2.0, news).iter().any(|x| matches!(x.0, Part::Widget(n) if player(&v.profile().unwrap().widgets[n])));
        assert!(playing(&v, &news));
        news.song = None;
        assert!(!playing(&v, &news));
    }
    /// Smaller before left out, and what is still left out is told to the page.
    #[test]
    fn widgets_that_do_not_fit_are_smaller_or_said() {
        let (mut v, news) = (view(), sample_news());
        v.memory.profile = "code".into();
        v.config.custom.widget_size = 1.4;
        let fits = |v: &View, size, k| {
            let m = screen(size);
            let l = v.place(&m, k, &news);
            let shown = l.iter().filter(|x| matches!(x.0, Part::Widget(_))).count();
            let out = v.out(&m, &l, &news);
            assert_eq!(shown + out.len(), v.profile().unwrap().widgets.len(), "{size:?} {out:?}");
            (l.iter().find(|x| matches!(x.0, Part::Widget(_))).map_or(0.0, |x| x.2 / k), out)
        };
        // the upright monitor of the report: all of them, and less than what was asked for
        let (u, out) = fits(&v, [1080, 1920], 1.25);
        assert!(out.is_empty() && u < 1.39, "{u} {out:?}");
        let (u, out) = fits(&v, [2560, 1440], 1.0);
        assert!(out.is_empty() && (u - 1.4).abs() < 0.01, "{u} {out:?}");
        let (u, out) = fits(&v, [1280, 720], 2.0);
        println!("1280x720 at 200 %: {u} {out:?}");
        assert!(!out.is_empty());
        v.config.widgets = false;
        assert!(v.out(&screen([1280, 720]), &[], &news).is_empty());
    }
    /// Where the widget of games is, with how many of its games can be pressed.
    fn shelf(v: &View, news: &News, size: [i32; 2], k: f32) -> Option<([i32; 4], f32, usize)> {
        let n = v.profile().unwrap().widgets.iter().position(|w| w.what == "library").unwrap();
        let (p, at, k) = v.place(&screen(size), k, news).into_iter().find(|x| x.0 == Part::Widget(n))?;
        Some((at, k, hits(v, &p, at, k, news).iter().filter(|h| matches!(h.act, Act::Game(_))).count()))
    }
    fn many_games(n: usize) -> News {
        let mut news = sample_news();
        news.picks = (0..n).map(|n| feed::Game { id: n.to_string(), name: format!("Um jogo de nome comprido {n}"), ..Default::default() }).collect();
        news.games = news.picks.iter().take(8).cloned().collect();
        news
    }
    #[test]
    fn the_games_have_the_size_and_the_count_of_the_person() {
        let mut v = view();
        v.memory.profile = "play".into();
        let tall = |b: ([i32; 4], f32, usize)| (b.0[3] - b.0[1]) as f32 / b.1;
        // nothing chosen: one line of four pictures of 92, under the head
        let news = many_games(12);
        let plain = shelf(&v, &news, [2560, 1440], 1.0).unwrap();
        assert_eq!(plain.2, 4);
        let head = tall(plain) - 92.0;
        for (size, across, high) in [(Size::Small, 5, 56.0), (Size::Medium, 4, 92.0), (Size::Large, 3, 128.0)] {
            for count in [1, 12] {
                v.config.custom.games = Games { size, count: Some(count), ..Default::default() };
                let b = shelf(&v, &news, [2560, 1440], 1.0).unwrap();
                assert_eq!(b.2, count, "{size:?} {count}");
                let lines = count.div_ceil(across) as f32;
                let name = if size == Size::Large { 3.0 + v.kit.wide("Aj", Face::Text, 11.5)[1] } else { 0.0 };
                assert!((tall(b) - (head + lines * (high + name) + (lines - 1.0) * 8.0)).abs() <= 2.0, "{size:?} {count} {}", tall(b));
            }
        }
        // on any screen: inside it, over no other widget, and with fewer lines where there is no room
        v.config.custom.games = Games { size: Size::Large, count: Some(12), ..Default::default() };
        let mut cut = false;
        for (size, k) in SCREENS {
            let m = screen(size);
            let all = v.place(&m, k, &news);
            let own: Vec<_> = all.iter().filter(|x| matches!(x.0, Part::Widget(_) | Part::Bar(_))).collect();
            for (n, a) in own.iter().enumerate() {
                assert!(inside(a.1, m.at), "{size:?} {k} {:?}", a.1);
                assert!(own[n + 1..].iter().all(|b| !touch(a.1, b.1)), "{size:?} {k} {:?} over another", a.0);
            }
            if let Some(b) = shelf(&v, &news, size, k) {
                assert!(b.2 > 0 && b.2 % 3 == 0, "{size:?} {k} {}", b.2);
                cut |= b.2 < 12;
            }
        }
        assert!(cut);
        // only the pinned ones, and none was: it says so, and the widget is there
        v.config.custom.games = Games { only: true, ..Default::default() };
        let mut none = many_games(0);
        none.games = news.games.clone();
        assert_eq!(shelf(&v, &none, [2560, 1440], 1.0).unwrap().2, 0);
        assert_eq!(v.games_choice().count, Some(4));
    }
    #[test]
    fn a_pc_with_nothing_to_tell_and_one_with_long_names() {
        let mut v = view();
        v.pc = Pc::default();
        v.clips.clear();
        v.user = "Uma pessoa com um nome que não acaba nunca mais de tão comprido que ele é".into();
        let long = "Um nome que não cabe em lugar nenhum desta tela, por maior que ela seja, com 日本語 no fim".to_string();
        let mut full = sample_news();
        full.repos.iter_mut().for_each(|r| (r.name, r.branch) = (long.clone(), long.clone()));
        full.ports.iter_mut().for_each(|p| p.0 = long.clone());
        full.games.iter_mut().chain(&mut full.picks).for_each(|g| g.name = long.clone());
        full.played.as_mut().unwrap().name = long.clone();
        full.machine.gpu.as_mut().unwrap().name = long.clone();
        (full.song.as_mut().unwrap().title, full.song.as_mut().unwrap().artist) = (long.clone(), long.clone());
        for news in [News::default(), full] {
            for id in ["code", "play", "calm"] {
                v.memory.profile = id.into();
                for (size, k) in SCREENS {
                    for (p, at, k) in v.place(&screen(size), k, &news) {
                        hits(&v, &p, at, k, &news);
                    }
                }
            }
            v.clips = vec![long.clone(); 8];
            v.pc.battery = Some((0.07, false));
        }
    }
    #[test]
    fn menus_fit_and_say_everything() {
        let mut v = view();
        let news = sample_news();
        let e = |n: usize| Entry { id: n as u32, text: format!("Programa que pôs uma linha aqui {n}"), kids: if n == 3 { (0..30).map(|n| Entry { id: 100 + n, text: format!("Outra {n}"), ..Default::default() }).collect() } else { vec![] }, ..Default::default() };
        v.desk.theirs = Some(((0..14).map(e).collect(), (0..38).map(e).collect()));
        v.games = (0..8).map(|n| Choice { id: n.to_string(), name: format!("Jogo {n}"), ..Default::default() }).collect();
        for id in ["code", "play"] {
            v.memory.profile = id.into();
            for (size, k) in SCREENS {
                let m = screen(size).at;
                for by in [[0, 0], [size[0] / 3, size[1] / 4], [size[0] - 1, size[1] - 1]] {
                    let lines = v.desk_items(true, true, true);
                    let subs: Vec<String> = lines.iter().filter_map(|i| if let Some(Act::Sub(s)) = &i.act { Some(s.clone()) } else { None }).collect();
                    let count = lines.iter().filter(|i| !i.text.is_empty()).count();
                    v.pop = Some(Pop::Menu(lines));
                    let at = beside([by[0], by[1], by[0], by[1]], m, k, false, &v);
                    assert!(inside(at, m), "{size:?} {k} {at:?}");
                    let l = hits(&v, &Part::Pop, at, k, &news);
                    assert_eq!(l.len(), count, "{size:?} {k}");
                    for key in subs.into_iter().chain(["more/3".into()]) {
                        let b = l.iter().find(|h| matches!(&h.act, Act::Sub(s) if *s == key)).unwrap_or(&l[count - 1]).at.map(|x| (x * k) as i32);
                        let at = out_of([b[0] + at[0], b[1] + at[1], b[2] + at[0], b[3] + at[1]], m, k, &key, &v);
                        assert!(inside(at, m), "{key} {size:?} {k} {at:?}");
                        v.subs = vec![key.clone()];
                        let want = v.kids(&key).iter().filter(|i| i.act.is_some() && !i.text.is_empty()).count();
                        assert_eq!(hits(&v, &Part::Sub(0), at, k, &news).len(), want, "{key} {size:?} {k}");
                    }
                    v.subs.clear();
                }
            }
        }
    }
    #[test]
    fn the_right_button_has_options_on_every_part_of_the_bar() {
        let mut v = view();
        let news = sample_news();
        for net in [0, 2] {
            v.pc.net = net;
            for (a, wants) in [(Act::Volume, ["ms-settings:apps-volume", "ms-settings:sound"]), (Act::Quick, ["ms-settings:network-status", "control.exe"]), (Act::Charge, ["ms-settings:powersleep", "control.exe"]), (Act::Bell, ["ms-settings:dateandtime", "ms-settings:notifications"])] {
                let l = v.spot_items(&a, true).unwrap();
                assert!(wants.iter().all(|w| l.iter().any(|i| matches!(&i.act, Some(Act::Open(t, _)) if t == w))), "{a:?}");
                let count = l.iter().filter(|i| !i.text.is_empty()).count();
                v.pop = Some(Pop::Menu(l));
                for (size, k) in SCREENS {
                    let m = screen(size).at;
                    let at = beside([size[0] - 60, 0, size[0] - 20, (34.0 * k) as i32], m, k, false, &v);
                    assert!(inside(at, m), "{a:?} {size:?} {k} {at:?}");
                    assert_eq!(hits(&v, &Part::Pop, at, k, &news).len(), count, "{a:?} {size:?} {k}");
                }
            }
        }
        assert!(v.spot_items(&Act::Mark, true).is_none() && !v.spot_items(&Act::Bell, false).unwrap().iter().any(|i| matches!(i.act, Some(Act::Order(_)))));
    }
    #[test]
    fn the_start_menu_fits_and_is_never_empty() {
        let mut v = view();
        let news = sample_news();
        for (size, k) in SCREENS {
            let m = screen(size).at;
            for by in [[size[0] / 2 - 20, size[1] - (76.0 * k) as i32, size[0] / 2 + 20, size[1]], [0, 0, 60, (34.0 * k) as i32]] {
                for (all, query) in [(false, ""), (true, ""), (false, "co"), (false, "zzzz uma busca que não acaba e que não cabe no campo de procurar de jeito nenhum mesmo, com mais palavras")] {
                    v.typed = Typed { query: query.into(), all, skip: 0 };
                    v.pop = Some(Pop::Start);
                    let at = beside(by, m, k, false, &v);
                    assert!(inside(at, m), "{size:?} {k} {at:?}");
                    let size = [(at[2] - at[0]) as f32 / k, (at[3] - at[1]) as f32 / k];
                    let l = hits(&v, &Part::Pop, at, k, &news);
                    if query.is_empty() {
                        let n = l.iter().filter(|h| matches!(h.act, Act::Launch(_))).count();
                        assert!(n >= 2 && n == v.shown(size).len() && l.len() == n + 1 + FOOT, "{size:?} {all} {n}");
                    } else {
                        // the keyboard counts on the foot being the last ones
                        assert!(l.len() >= 2 + FOOT && !matches!(l[l.len() - FOOT - 1].act, Act::Energy) && matches!(l[l.len() - 1].act, Act::Energy), "{size:?} {query}");
                    }
                    assert!(v.tail(query, 200.0).is_empty() || v.kit.wide(&v.tail(query, 200.0), Face::Medium, 14.0)[0] <= 200.0);
                    if all {
                        // every program is reached going down
                        let mut seen = std::collections::BTreeSet::new();
                        for skip in 0..=v.deepest(size) {
                            v.typed.skip = skip;
                            seen.extend(v.shown(size));
                        }
                        assert_eq!(seen.len(), v.apps.len(), "{size:?}");
                    }
                }
            }
        }
        assert!(v.tail("abc", 500.0) == "abc" && v.tail(&"maçã ".repeat(60), 200.0).ends_with("maçã "));
    }
    #[test]
    fn the_windows_of_a_program_are_all_there() {
        let mut v = view();
        let news = sample_news();
        for (size, k) in SCREENS {
            let m = screen(size).at;
            let by = [size[0] / 2 - 20, size[1] - (70.0 * k) as i32, size[0] / 2 + 20, size[1]];
            let (_, [w, h]) = room(by, m, k);
            for n in [1, 2, 5, 7, 12, 40] {
                v.pop = Some(Pop::windows((0..n).map(|n| (n, format!("Janela {n}"))).collect(), [w, h - super::super::NAME]));
                let Some(Pop::Windows(_, across)) = v.pop else { unreachable!() };
                let at = beside(by, m, k, true, &v);
                assert!(inside(at, m), "{size:?} {k} {n} {at:?}");
                let l = hits(&v, &Part::Pop, at, k, &news);
                let seen = l.iter().filter(|h| matches!(h.act, Act::Window(_))).count();
                // more than what a small screen can show are counted in words
                assert!(seen == n as usize || across == 0 && seen >= 4 && n >= 7, "{size:?} {k} {n} {seen}");
                for (i, x) in l.iter().filter(|h| matches!(h.act, Act::Window(_))).enumerate().filter(|_| across > 0) {
                    let [tx, ty] = thumb(i, across);
                    assert!(tx >= x.at[0] && tx + THUMB[0] <= x.at[2] + 0.6 && ty > x.at[1] + 16.0 && (ty + THUMB[1] + 6.0 - x.at[3]).abs() < 1.5, "{i} {:?} {tx} {ty}", x.at);
                }
            }
        }
    }
    /// The windows of a program open over the place of its name, and a menu opens right above the dock.
    #[test]
    fn the_name_of_a_program_stays_under_its_windows() {
        let mut v = view();
        v.wave = Wave { up: 1.0, x: 300.0, away: 0.0 }; // the mouse is over the dock
        let c = v.kit.g.canvas([900, 160]).unwrap();
        let news = sample_news();
        let mut drawn = |pop: Option<Pop>, hot: Lit| {
            v.pop = pop;
            v.kit.on(&c, 1.0, true, |_| _ = v.paint(&Part::Dock(1), [900.0, 160.0], &news, hot)).unwrap();
            v.kit.g.read(&c, [900, 160]).unwrap()
        };
        let hot = [(2, 1.0)];
        let (alone, windows, menu) = (drawn(None, &hot), drawn(Some(Pop::windows(vec![(1, "a".into())], [800.0, 400.0])), &hot), drawn(Some(Pop::Menu(vec![])), &hot));
        assert!(alone == windows, "no name under the windows");
        assert!(alone != menu, "the name is over the last line of the menu");
    }
    #[test]
    fn the_short_day_is_in_the_order_of_the_long_one() {
        let mut v = view();
        assert_eq!((v.short_date(), v.long_date()), ("ter 29 dez".into(), "terça-feira, 29 de dezembro".into()));
        v.lang = Lang::En;
        assert_eq!((v.short_date(), v.long_date()), ("Tue Dec 29".into(), "Tuesday, December 29".into()));
    }
    #[test]
    fn a_menu_goes_on_with_the_program_it_was_opened_for() {
        let mut v = view();
        open(&mut v, 12);
        let items = v.app_items(v.tile("p9").unwrap());
        let end = items.iter().find_map(|i| if let Some(Act::End(k)) = &i.act { Some(k.clone()) } else { None }).unwrap();
        // others close while the menu is open, and the places change
        v.make_tiles(&[Win { h: 10, key: "p9".into(), exe: r"C:\p9.exe".into(), title: "x".into() }, Win { h: 11, key: "p10".into(), exe: r"C:\p10.exe".into(), title: "x".into() }]);
        assert_eq!(v.tile(&end).unwrap().open, [(10, "x".to_string())]);
        open(&mut v, 3);
        assert!(v.tile(&end).is_none());
    }
    #[test]
    fn monitors_one_over_the_other() {
        let m = |at: [i32; 4]| (Monitor { at, work: at, main: at[1] == 0, id: 0 }, 1.0);
        let l = [m([0, 0, 1920, 1080]), m([200, -1080, 2120, 0]), m([1920, 0, 3000, 1920])];
        let on = |b| nearest(&l, b).unwrap().0.at;
        assert_eq!(on([300, -40, 340, -2]), l[1].0.at);
        assert_eq!(on([300, 2, 340, 40]), l[0].0.at);
        assert_eq!(on([1900, 1000, 2000, 1000]), l[2].0.at);
        // out of all of them, as when a monitor was just taken away
        assert_eq!(on([-500, 500, -400, 510]), l[0].0.at);
        assert!(nearest(&[], [0; 4]).is_none());
    }
    #[test]
    fn a_touchpad_turns_little_by_little() {
        let mut kept = 0;
        assert_eq!([30, 30, 30, 30, 240, -120].map(|t| steps(&mut kept, t)), [0, 0, 0, 1, 2, -1]);
        // turning back does not wait for what was left of the other way
        assert_eq!([100, -120].map(|t| steps(&mut kept, t)), [0, -1]);
    }
    #[test]
    fn who_calls_and_a_processor_at_rest() {
        let mut v = view();
        v.calls.insert(2);
        assert!(v.called(&v.tiles[1]) && !v.called(&v.tiles[0]));
        assert_eq!(v.name("foo.explorer", "Foo"), "Foo");
        assert!(["explorer", r"c:\windows\explorer.exe", "microsoft.windows.explorer"].iter().all(|k| v.name(k, "x") == "Explorador de Arquivos"));

    }
    #[test]
    fn the_day_stays_inside_the_ring() {
        let mut v = view();
        for lang in [Lang::Pt, Lang::En] {
            v.lang = lang;
            for (week, month) in (0..7).flat_map(|d| (1..=12).map(move |m| (d, m))) {
                (v.time.week, v.time.month, v.time.day) = (week, month, 28);
                for w in [126.0, 150.0, 200.0, 250.0, 466.0, 900.0] {
                    let size = (w * 0.193f32 * 0.25).clamp(11.0, 18.0);
                    let d = v.date(w * 0.78, size);
                    assert!(v.kit.wide(&d, Face::Text, size)[0] <= w * 0.78 && (w < 466.0 || d == v.long_date()), "{d} {w}");
                }
            }
        }
    }

    /// One widget alone in the set in use.
    fn alone(v: &mut View, w: Widget) {
        v.theme.profiles = vec![Profile { id: "one".into(), widgets: vec![w], ..Default::default() }];
        v.memory.profile = "one".into();
    }
    /// What is seen of a widget: its height, its points, and where it and the words of its song go.
    fn seen(v: &mut View, w: &Widget, news: &News) -> (f32, Vec<u8>, Vec<(Part, [i32; 4])>) {
        alone(v, w.clone());
        let tall = v.tall(w, news);
        let c = v.kit.g.canvas([900, 700]).unwrap();
        v.kit.on(&c, 1.0, true, |_| {
            let mut hits = vec![];
            v.draw_widget(w, [w.wide(), tall], news, &mut hits);
            assert!(hits.iter().all(|x| x.at[0] >= -0.6 && x.at[2] <= w.wide() + 0.6 && x.at[3] <= tall + 0.6), "{} {:?}", w.name(), hits.iter().map(|x| x.at).collect::<Vec<_>>());
        }).unwrap();
        let places = v.place(&screen([2560, 1440]), 1.0, news).into_iter().filter(|x| matches!(x.0, Part::Widget(_) | Part::Words)).map(|x| (x.0, x.1)).collect();
        (tall, v.kit.g.read(&c, [900, 700]).unwrap(), places)
    }
    /// A PC that has something for every option of every widget.
    fn plenty() -> News {
        let mut news = many_games(12);
        news.repos = (0..6).map(|n| feed::Repo { name: format!("projeto {n}"), branch: "main".into(), changed: Some(n), ..Default::default() }).collect();
        news.ports = (0..10).map(|n| ("node".into(), 3000 + n)).collect();
        news
    }
    #[test]
    fn every_option_of_every_widget_changes_what_is_seen() {
        let mut v = view();
        v.clips = (0..8).map(|n| format!("texto {n}")).collect();
        v.time.hour = 15;
        let mut none = plenty();
        none.picks.clear();
        // with the hour of 12 and of 24, and with no game chosen
        let places = [(false, plenty()), (true, plenty()), (false, none)];
        for kind in desk_model::shell::WIDGETS {
            let plain = Widget::plain(kind);
            assert!(!options::of(kind).is_empty(), "{kind}");
            for o in options::of(kind) {
                let mut others = vec![];
                let first = plain.value(o.key);
                match o.ask {
                    options::Ask::Flag { .. } => others.push(options::step(o, &first, true)),
                    options::Ask::Pick(l) => others.extend(l.iter().map(|x| serde_json::Value::from(x.0)).filter(|x| *x != first)),
                    options::Ask::Count { from, to, .. } => others.extend([from, to].map(serde_json::Value::from).into_iter().filter(|x| *x != first)),
                }
                for value in others {
                    let mut w = plain.clone();
                    w.choose(o.key, value.clone());
                    let changes = places.iter().any(|(half, news)| {
                        v.config.custom.half_day = *half;
                        // another size for all the games than the one that is asked of this widget
                        v.config.custom.games.size = if o.key == "size" && value == "medium" { Size::Small } else { Size::Medium };
                        seen(&mut v, &plain, news) != seen(&mut v, &w, news)
                    });
                    assert!(changes, "{kind} {} {value}", o.key);
                }
            }
        }
    }
    #[test]
    fn a_widget_with_nothing_chosen_says_so_and_a_clock_ticks() {
        let mut v = view();
        let news = sample_news();
        let mut w = Widget::plain("machine");
        ["cpu", "gpu", "ram", "heat", "title"].iter().for_each(|k| w.choose(k, false.into()));
        assert!(v.tall(&w, &news) > 30.0);
        let mut c = Widget::plain("clock");
        assert!(!v.ticks(&c));
        let at = |v: &mut View, c: &Widget, second| {
            v.second = second;
            seen(v, c, &news).1
        };
        assert!(at(&mut v, &c, 1) == at(&mut v, &c, 31), "nothing of it changes by itself");
        c.choose("seconds", true.into());
        assert!(v.ticks(&c) && at(&mut v, &c, 1) != at(&mut v, &c, 31));
        assert_eq!((hour_of(v.time, false, Some(7)), hour_of(Time { hour: 0, ..v.time }, true, None), hour_of(Time { hour: 13, ..v.time }, true, Some(75))), ("11:03:07".into(), "12:03 AM".into(), "1:03:59 PM".into()));
        // the narrowest and the widest, with everything on
        for wide in [180.0, 900.0] {
            for kind in desk_model::shell::WIDGETS {
                let mut w = Widget::plain(kind);
                w.size[0] = wide;
                for o in options::of(kind).iter().filter(|o| matches!(o.ask, options::Ask::Flag { .. })) {
                    w.choose(o.key, true.into());
                }
                w.choose("hours", "12".into());
                seen(&mut v, &w, &news);
            }
        }
        // a player without a song is there only to be edited
        let quiet = News::default();
        alone(&mut v, Widget { at: "bottom".into(), ..Widget::plain("player") });
        let there = |v: &View| v.place(&screen([2560, 1440]), 1.0, &quiet).iter().any(|x| x.0 == Part::Widget(0));
        assert!(!there(&v));
        v.edit_begin(v.theme.clone(), None, vec![], &quiet);
        alone(&mut v, Widget { at: "bottom".into(), ..Widget::plain("player") });
        assert!(v.place_all(&screen([2560, 1440]), 1.0, &quiet).iter().any(|x| x.0 == Part::Widget(0)));
        assert_eq!(v.games_wanted().len(), 1);
    }
    fn put(kind: &str, anchor: place::Anchor, scale: f32) -> Widget {
        Widget { place: Some(place::Place { anchor, ..Default::default() }), scale, ..Widget::plain(kind) }
    }
    #[test]
    fn what_has_a_place_stays_inside_the_area() {
        use place::Anchor::*;
        let (mut v, news) = (view(), plenty());
        for anchor in [TopLeft, Top, TopRight, Left, Center, Right, BottomLeft, Bottom, BottomRight] {
            for scale in [0.6, 1.0, 2.0] {
                let l: Vec<Widget> = desk_model::shell::WIDGETS.iter().map(|k| {
                    let mut w = put(k, anchor, scale);
                    // far out of it, as a file written by hand may say
                    w.place.as_mut().unwrap().x = if scale > 1.5 { 100_000 } else { 0 };
                    if *k == "player" {
                        w.choose("lyrics", true.into());
                    }
                    w
                }).collect();
                let count = l.len();
                v.theme.profiles = vec![Profile { id: "one".into(), widgets: l, ..Default::default() }];
                v.memory.profile = "one".into();
                for (size, k) in SCREENS {
                    let m = screen(size);
                    let area = v.area(&m, k).map(|x| (x * k).round() as i32);
                    let all = v.place(&m, k, &news);
                    assert_eq!(all.iter().filter(|x| matches!(x.0, Part::Widget(_))).count(), count, "{anchor:?} {scale} {size:?} {k}");
                    assert!(v.out(&m, &all, &news).is_empty());
                    for (p, at, k2) in &all {
                        assert!(inside(*at, m.at), "{anchor:?} {scale} {size:?} {k} {p:?} {at:?}");
                        if matches!(p, Part::Widget(_) | Part::Words) {
                            assert!(inside(*at, area), "{anchor:?} {scale} {size:?} {k} {p:?} {at:?} {area:?}");
                            hits(&v, p, *at, *k2, &news);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn a_widget_without_a_place_stays_off_the_ones_that_have_one() {
        let (mut v, news) = (view(), sample_news());
        let l = vec![put("gpu", place::Anchor::TopLeft, 1.0), Widget { at: "left".into(), ..Widget::plain("ports") }, put("repos", place::Anchor::Bottom, 1.0), Widget { at: "bottom".into(), ..Widget::plain("player") }];
        v.theme.profiles = vec![Profile { id: "one".into(), widgets: l, ..Default::default() }];
        v.memory.profile = "one".into();
        let all = v.place(&screen([2560, 1440]), 1.0, &news);
        let own: Vec<_> = all.iter().filter(|x| matches!(x.0, Part::Widget(_) | Part::Words)).collect();
        assert_eq!(own.iter().filter(|x| matches!(x.0, Part::Widget(_))).count(), 4);
        for (n, a) in own.iter().enumerate() {
            assert!(own[n + 1..].iter().all(|b| !touch(a.1, b.1)), "{:?} {:?}", a.0, a.1);
        }
    }
    #[test]
    fn a_widget_goes_to_its_monitor_and_comes_back_when_it_leaves() {
        let (mut v, news) = (view(), sample_news());
        let first = screen([2560, 1440]);
        let second = Monitor { at: [2560, 0, 4480, 1080], work: [2560, 0, 4480, 1040], main: false, id: 7 };
        let mut w = put("gpu", place::Anchor::TopRight, 1.0);
        w.place.as_mut().unwrap().monitor = second.name();
        alone(&mut v, w);
        let on = |v: &View, m: &Monitor| v.place(m, 1.0, &news).into_iter().find(|x| x.0 == Part::Widget(0)).map(|x| x.1);
        v.screens = vec![(first, 1.0), (second, 1.0)];
        assert!(on(&v, &first).is_none() && inside(on(&v, &second).unwrap(), second.at));
        v.screens = vec![(first, 1.0)];
        assert!(inside(on(&v, &first).unwrap(), first.at));
        // Windows's own bar keeps its place
        v.config.bars = Layout::Windows;
        assert_eq!(v.area(&second, 1.0), [2560.0, 0.0, 4480.0, 1040.0]);
    }
    #[test]
    fn a_dock_at_a_side_is_inside_and_over_nothing() {
        let (mut v, news) = (view(), sample_news());
        v.memory.profile = "code".into();
        for edge in [Edge::Left, Edge::Right] {
            for (count, grow) in [(3, None), (40, Some(1.8))] {
                (v.config.custom.dock_side, v.config.custom.dock_grow) = (Some(edge), grow);
                open(&mut v, count);
                for (size, k) in SCREENS {
                    let m = screen(size);
                    let all = v.place(&m, k, &news);
                    let (p, at, k2) = all.iter().find(|x| matches!(x.0, Part::Dock(_))).unwrap();
                    let Part::Dock(n) = p else { unreachable!() };
                    let what = format!("{edge:?} {count} {size:?} {k}");
                    assert!(inside(*at, m.at), "{what} {at:?}");
                    let [w, h] = [(at[2] - at[0]) as f32 / k2, (at[3] - at[1]) as f32 / k2];
                    let s = v.surfaces()[*n].clone();
                    let b = v.dock_box(&s, w, h);
                    let panel = [b[0] * k2, b[1] * k2, b[2] * k2, b[3] * k2].map(|x| x.round() as i32);
                    let panel = [panel[0] + at[0], panel[1] + at[1], panel[2] + at[0], panel[3] + at[1]];
                    assert!(inside(panel, m.at) && panel[3] - panel[1] > panel[2] - panel[0], "{what} {panel:?}");
                    for other in all.iter().filter(|x| matches!(x.0, Part::Widget(_) | Part::Words | Part::Bar(_))) {
                        assert!(!touch(panel, other.1), "{what} {:?} {:?} over {panel:?}", other.0, other.1);
                    }
                    let l = hits(&v, p, *at, *k2, &news);
                    assert!(l.iter().all(|x| if edge == Edge::Left { x.at[0].abs() < 0.6 } else { (x.at[2] - w).abs() < 0.6 }), "{what}");
                    // one under the other
                    assert!(l.windows(2).all(|x| x[1].at[1] >= x[0].at[3] - 0.6), "{what}");
                    let apps: Vec<String> = l.iter().flat_map(|h| match &h.act { Act::App(k) => vec![k.clone()], Act::More(l) => l.clone(), _ => vec![] }).collect();
                    assert_eq!(apps.len(), v.tiles.len(), "{what}");
                    let last = v.tiles.iter().filter(|t| t.pinned).count() - 1;
                    assert_eq!((v.pin_at(&s, h, 0.0), v.pin_at(&s, h, h)), (0, last.min(v.pin_at(&s, h, h))), "{what}");
                    // awake, with the mouse on it and its name beside
                    v.wave = Wave { up: 1.0, x: h / 2.0, away: 0.0 };
                    let c = v.kit.g.canvas([8, 8]).unwrap();
                    v.kit.on(&c, *k2, true, |_| _ = v.paint(p, [w, h], &news, &[(1, 1.0)])).unwrap();
                    v.wave = Wave::default();
                }
            }
        }
    }
    #[test]
    fn the_start_menu_has_the_size_of_the_person() {
        let mut v = view();
        v.apps = (0..80).map(|n| App { name: format!("Programa {n}"), ..v.apps[0].clone() }).collect();
        v.pop = Some(Pop::Start);
        for (chosen, size) in [(None, START), (Some([5, 3]), [544.0, 452.0]), (Some([9, 6]), [928.0, 716.0])] {
            v.config.custom.start_size = chosen;
            let at = v.pop_size([2000.0, 2000.0]);
            assert_eq!((v.start_size(), at), (size, size));
            let [across, lines] = v.config.custom.start_size().map(|x| x as usize);
            assert_eq!((v.columns(at[0]), v.lines(at[1])), (across, lines));
        }
        // the room still counts
        assert_eq!(v.pop_size([700.0, 400.0]), [700.0, 400.0]);
    }
    #[test]
    fn twelve_sets_with_long_names_still_fit_on_the_bar() {
        let (mut v, news) = (view(), sample_news());
        v.theme.profiles = (0..12).map(|n| Profile { id: n.to_string(), icon: desk_model::sections::ICONS[n].into(), name: ["pt-BR", "en-US"].map(|l| (l.to_string(), "Um conjunto de 24 letras".to_string())).into(), widgets: vec![] }).collect();
        v.memory.profile = "7".into();
        for bars in [Layout::Theme, Layout::Single] {
            v.config.bars = bars;
            for (size, k) in SCREENS {
                for (p, at, k) in v.place(&screen(size), k, &news) {
                    if matches!(p, Part::Bar(_)) {
                        let l = hits(&v, &p, at, k, &news);
                        for (n, a) in l.iter().enumerate() {
                            assert!(l[n + 1..].iter().all(|b| a.at[2] <= b.at[0] + 0.6 || a.at[0] >= b.at[2] - 0.6), "{size:?} {k} {:?} over another", a.act);
                        }
                    }
                }
            }
        }
        let all = v.desk_items(false, false, false);
        assert!(all.iter().any(|i| matches!(i.act, Some(Act::Edit))));
    }
}
