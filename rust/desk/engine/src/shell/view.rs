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
/// The dock under the mouse: how far it woke up, where the mouse is, how far it went away.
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
/// The limits of frames of the menu.
pub const LIMITS: [u32; 6] = [60, 90, 120, 141, 165, 240];
pub enum Pop {
    Menu(Vec<Item>),
    /// Our Start menu.
    Start,
    Tray,
    Windows(Vec<(isize, String)>),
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
    pub clips: Vec<String>,
    pub names: HashMap<String, String>,
    /// The ones whose target Windows does not know (`Face.lost`).
    pub lost: std::collections::HashSet<String>,
    pub wave: Wave,
    pub pop: Option<Pop>,
    /// The menus that are open out of it, by their names (`kids`).
    pub subs: Vec<String>,
    pub desk: Desk,
    /// For the menus: the last games, with their covers among the pictures, and the projects.
    pub games: Vec<(String, String)>,
    pub repos: Vec<String>,
    pub icons: Vec<Icon>,
    pub tip: String,
    /// What the icons of the desktop take on the left, when they stay.
    pub aside: f32,
    pub apps: Vec<App>,
    pub typed: Typed,
    /// Who is signed in.
    pub user: String,
}
/// Of the Start menu: its size, and the tiles of a line and lines of the first page.
pub const START: [f32; 2] = [640.0, 540.0];
const TILES: usize = 6;
const TILE: f32 = 88.0;
const LINE: f32 = 42.0;
/// Space around the dock where icons that grow and their names are drawn.
pub const OVER: f32 = 58.0;
const SIDE: f32 = 70.0;
pub const THUMB: [f32; 2] = [214.0, 134.0];

fn text<A>(s: impl Into<String>, f: Face, size: f32, i: Ink) -> Node<A> {
    Node::Text(s.into(), f, size, i, Side::Start)
}
fn pad<A>(p: [f32; 4], n: Node<A>) -> Node<A> {
    Node::Pad(p, Box::new(n))
}
fn grown<A>(n: Node<A>) -> Node<A> {
    Node::Grow(Box::new(n))
}
/// Of the three groups of a bar: do they fit side by side?
fn fits(w: f32, [a, b, c]: [f32; 3]) -> bool {
    20.0 + a + c + if b > 0.0 { b + 40.0 } else { 20.0 } <= w
}
/// Where the middle one begins: in the middle, or as near to it as the others let it.
fn middle(w: f32, [a, b, c]: [f32; 3]) -> f32 {
    ((w - b) / 2.0).min(w - 10.0 - c - 20.0 - b).max(10.0 + a + if a > 0.0 { 20.0 } else { 0.0 })
}
/// At most `max` letters, with a sign that there were more.
fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.into() } else { s.chars().take(max - 1).collect::<String>().trim_end().to_string() + "…" }
}
fn button(act: Act, tip: &str, on: bool, kid: Node<Act>) -> Node<Act> {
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
        if key.ends_with("explorer") || key.ends_with(r"\explorer.exe") || key.ends_with(r"\darkhubfiles.exe") {
            return self.tx("Explorador de Arquivos", "File Explorer").into(); // the file only calls itself Windows Explorer
        }
        if key.ends_with(r"\windowsterminal.exe") {
            return "Terminal".into();
        }
        self.names.get(key).cloned().unwrap_or_else(|| or.into())
    }
    /// What can be done with a program of the dock.
    pub fn app_items(&self, n: usize) -> Vec<Item> {
        let t = &self.tiles[n];
        let low = t.exe.to_lowercase();
        let i = |icon, pt, en, act| Item::from((icon, self.tx(pt, en).to_string(), act));
        let mut l = vec![if t.open.is_empty() { i("ExternalLink", "Abrir", "Open", Act::Again(n)) } else { i("Plus", "Abrir outra janela", "Open another window", Act::Again(n)) }];
        let folders = ["\\explorer.exe", "\\darkhubfiles.exe"].iter().any(|e| low.ends_with(e)) || low == "explorer.exe";
        if low.ends_with(".exe") && !folders {
            // DarkHub itself always is
            if !low.ends_with("\\darkhub.exe") {
                l.push(i("Shield", "Abrir como administrador", "Open as administrator", Act::Raise(n)));
            }
            // nobody opens the folder of the ones of the Store
            if low.contains('\\') && !low.contains("\\windowsapps\\") && !low.contains("\\systemapps\\") {
                l.push(i("FolderOpen", "Abrir o local do arquivo", "Open the file location", Act::Where(n)));
            }
        }
        l.push(Item::default());
        l.push(if t.pinned { i("Pin", "Tirar da dock", "Take off the dock", Act::Pin(n)) } else { i("Pin", "Manter na dock", "Keep on the dock", Act::Pin(n)) });
        if !t.open.is_empty() {
            l.push(Item::default());
            l.push(i("Minus", "Minimizar", "Minimize", Act::Down(n)));
            l.push(match t.open.len() {
                1 => i("X", "Fechar a janela", "Close the window", Act::ShutAll(n)),
                all => Item::from(("X", self.tx("Fechar as {n} janelas", "Close the {n} windows").replace("{n}", &all.to_string()), Act::ShutAll(n))),
            });
            // ending the one of Windows would take the desktop along
            if !low.ends_with("explorer.exe") {
                l.push(i("XCircle", "Finalizar tarefa", "End task", Act::End(n)));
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
    /// Smaller icons when they do not all fit.
    fn dock_icon(&self, s: &Surface, wide: f32) -> f32 {
        let l = self.spots(s);
        let lines = l.iter().filter(|x| **x == Spot::Line).count() as f32;
        ((wide - 2.0 * SIDE - 24.0 - lines * 15.0) / (l.len() as f32 - lines).max(1.0) - 8.0).clamp(24.0, s.icon)
    }
    /// Left and width of each spot of a dock at rest, from the left of its panel, and the width of it.
    fn rest(&self, s: &Surface, icon: f32) -> (Vec<(f32, f32)>, f32) {
        let mut x = 12.0;
        let l = self.spots(s).iter().map(|p| {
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

    /// Everything on a monitor, in pixels of the desktop.
    /// Each one with its scale: the widgets have a size of their own.
    pub fn place(&self, m: &Monitor, k: f32, news: &News) -> Vec<(Part, [i32; 4], f32)> {
        let mut all = vec![];
        let u = self.config.custom.widget_size.clamp(*custom::WIDGET.start(), *custom::WIDGET.end());
        let [l, t, r, b] = m.at.map(|x| x as f32 / k);
        let (mut top, mut bottom) = (t, b);
        for (n, s) in self.surfaces().iter().enumerate().filter(|s| s.1.monitors == On::All || m.main) {
            match (s.kind, s.edge) {
                (Kind::Bar, Edge::Top) => {
                    all.push((Part::Bar(n), [l, top, r, top + s.size]));
                    top += s.size;
                }
                (Kind::Bar, Edge::Bottom) => {
                    all.push((Part::Bar(n), [l, bottom - s.size, r, bottom]));
                    bottom -= s.size;
                }
                (Kind::Dock, _) => {
                    let wide = r - l;
                    let w = (self.rest(s, self.dock_icon(s, wide)).1 + 2.0 * SIDE).min(wide);
                    let x = l + (wide - w) / 2.0;
                    all.push((Part::Dock(n), [x, bottom - self.dock_tall(s) - OVER, x + w, bottom]));
                    bottom -= self.dock_tall(s);
                }
            }
        }
        let hour = match self.config.custom.clock {
            Clock::Main => m.main,
            Clock::All => true,
            Clock::Off => false,
        };
        if self.config.widgets && (m.main || hour) {
            if self.config.bars == Layout::Windows {
                (top, bottom) = (m.work[1] as f32 / k, m.work[3] as f32 / k);
            }
            let tall = r - l < b - t;
            let p = &self.theme.wallpaper.place;
            let [x, y] = if tall { p.portrait } else { p.landscape };
            let round = p.radius * (r - l).min(b - t);
            let (x, y) = (l + (r - l) * x, t + (b - t) * y);
            let ring = [x - round, y - round, x + round, y + round];
            if hour {
                all.push((Part::Clock, [x - round, y - round * 0.5, x + round, y + round * 0.5]));
            }
            let empty = vec![];
            let widgets = self.profile().filter(|_| m.main).map_or(&empty, |p| &p.widgets);
            let mut down = [top + 32.0, top + 32.0];
            for (n, w) in widgets.iter().enumerate() {
                let node = self.widget(w, news);
                let wide = if w.size[0] > 0.0 { w.size[0] } else { 320.0 };
                let h = self.kit.size(&node, wide)[1].ceil() * u;
                let wide = wide * u;
                let (x, y) = match w.at.split(' ').next().unwrap_or_default() {
                    "bottom" => (l + (r - l - wide) / 2.0, bottom - h - 24.0),
                    side => {
                        let i = usize::from(side == "right");
                        let x = if i == 1 { r - 28.0 - wide } else { l + 28.0 + self.aside };
                        let y = custom::past(ring, [x, down[i], x + wide, down[i] + h]);
                        // what does not fit is not drawn over the dock
                        if y + h > bottom - 16.0 {
                            continue;
                        }
                        down[i] = y + h + 14.0;
                        (x, y)
                    }
                };
                if player(w) {
                    if news.song.is_none() {
                        continue; // nothing playing is nothing to show
                    }
                    if w.flag("lyrics") && self.memory.lyrics != Some(false) {
                        all.push((Part::Words, [x, y - 12.0 - 62.0 * u, x + wide, y - 12.0]));
                    }
                }
                all.push((Part::Widget(n), [x, y, x + wide, y + h]));
            }
        }
        all.into_iter().map(|(p, b)| {
            let k2 = if matches!(p, Part::Widget(_) | Part::Words) { k * u } else { k };
            (p, b.map(|x| (x * k).round() as i32), k2)
        }).collect()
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
                self.panel([0.0, 0.0, w, h], 14.0, self.config.custom.widget_fill.unwrap_or(0.82).clamp(0.0, 1.0));
                k.put(&self.widget(x, news), [0.0, 0.0, w, h], hot, &mut hits);
            }
            Part::Clock => {
                // of the drawing: the ring is around it
                let size = w * 0.193;
                let t = self.time;
                k.text(&self.hour(t), Face::Display, size, k.ink(Ink::Strong), [0.0, h * 0.5 - size * 0.86, w, h], Side::Center);
                k.text(&self.long_date(), Face::Text, (size * 0.25).clamp(11.0, 18.0), k.ink(Ink::Muted), [0.0, h * 0.5 + size * 0.42, w, h], Side::Center);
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
            Part::Pop => {
                if matches!(self.pop, Some(Pop::Start)) {
                    self.start(w, h, hot, &mut hits);
                    return hits;
                }
                self.panel([0.0, 0.0, w, h], 12.0, 0.97);
                if let Some(n) = self.popped() {
                    k.put(&n, [0.0, 0.0, w, h], hot, &mut hits);
                }
            }
            Part::Sub(n) => {
                self.panel([0.0, 0.0, w, h], 12.0, 0.97);
                if let Some(key) = self.subs.get(*n) {
                    k.put(&self.menu(&self.kids(key), n + 1), [0.0, 0.0, w, h], hot, &mut hits);
                }
            }
        }
        hits
    }
    fn panel(&self, b: Box4, round: f32, a: f32) {
        self.kit.fill(b, round, self.kit.ink(Ink::Panel), a);
        self.kit.edge(b, round, self.kit.ink(Ink::Line), 1.0);
    }

    // ------------------------------------------------------------- the bar
    /// The three groups of a bar and how wide each one is. On a narrow monitor (on its side, or with big letters) they say less
    /// until none is over another: first the song, then the names of the profiles, and at last the icons are smaller.
    fn groups(&self, s: &Surface, w: f32, news: &News) -> ([Node<Act>; 3], [f32; 3]) {
        let programs = |l: &[desk_model::shell::Item]| l.iter().any(|i| i.what == "pinned");
        let row = |l: &[desk_model::shell::Item], s: &Surface, tight| Node::Row(if s.size > 40.0 { 6.0 } else { 2.0 }, l.iter().filter_map(|i| self.item(&i.what, s, news, tight)).collect());
        let mut s = s.clone();
        let mut tight = 0;
        loop {
            let all = [row(&s.start, &s, tight), row(&s.center, &s, tight), row(&s.end, &s, tight)];
            let wide = [0, 1, 2].map(|n| self.kit.size(&all[n], 1e5)[0]);
            if fits(w, wide) {
                return (all, wide);
            }
            match tight {
                0..=3 => tight += 1,
                4 if !programs(&s.center) && !s.center.is_empty() => s.center.clear(),
                _ if (programs(&s.start) || programs(&s.center)) && s.icon > 20.0 => s.icon -= 2.0,
                _ => {
                    // nothing more to take away: the end is the one that is always whole
                    let room = (w - 40.0 - wide[2]).max(0.0);
                    let a = wide[0].min(room);
                    return (all, [a, wide[1].min(room - a), wide[2]]);
                }
            }
        }
    }
    /// `tight`: how much a bar that is too narrow leaves out.
    fn item(&self, what: &str, s: &Surface, news: &News, tight: u8) -> Option<Node<Act>> {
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
                Node::Row(2.0, self.theme.profiles.iter().enumerate().map(|(n, p)| {
                    let on = now.as_ref() == Some(&p.id);
                    let name = Theme::said(&p.name, if self.lang == Lang::Pt { "pt-BR" } else { "en-US" });
                    let i = if on { Ink::Strong } else { Ink::Muted };
                    button(Act::Profile(n), name, on, if tight > 1 { small(Node::Icon(drawing(&p.icon), 15.0, i)) } else { pad([8.0, y, 9.0, y], Node::Row(7.0, vec![Node::Icon(drawing(&p.icon), 15.0, i), text(name, Face::Medium, 12.5, i)])) })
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
                    0 => ("Globe", Ink::Line),
                    1 => ("Network", Ink::Text),
                    _ => ("Wifi", Ink::Text),
                };
                button(Act::Quick, self.tx("Rede e ajustes rápidos", "Network and quick settings"), false, small(Node::Icon(i, 16.0, c)))
            }
            "volume" if self.pc.sound => button(Act::Volume, self.tx("Volume: roda do mouse muda, clique silencia", "Volume: the wheel changes it, a click mutes"), false, small(Node::Row(6.0, vec![Node::Icon("Volume", 16.0, if self.pc.mute { Ink::Line } else { Ink::Text }), text(if self.pc.mute { self.tx("mudo", "mute").to_string() } else { format!("{:.0}", self.pc.volume * 100.0) }, Face::Mono, 11.5, Ink::Muted)]))),
            "battery" => {
                let (v, plugged) = self.pc.battery?;
                let c = if v < 0.15 && !plugged { Ink::Bad } else { Ink::Text };
                button(Act::Quick, "", false, small(Node::Row(6.0, vec![Node::Icon(if plugged { "Zap" } else { "Battery" }, 16.0, c), text(format!("{:.0}%", v * 100.0), Face::Mono, 11.5, Ink::Muted)])))
            }
            "clock" => button(Act::Bell, self.tx("Avisos e calendário", "Notifications and calendar"), false, small(text(format!("{}  {}", self.short_date(), self.hour(time)), Face::Mono, 12.0, Ink::Text))),
            "notifications" => button(Act::Bell, self.tx("Avisos e calendário", "Notifications and calendar"), false, small(icon("Bell"))),
            "pinned" | "running" => {
                let l: Vec<_> = self.tiles.iter().enumerate().filter(|t| t.1.pinned == (what == "pinned")).map(|(n, t)| {
                    let size = s.icon - 8.0;
                    let on = self.is_front(t);
                    let face = match self.drawn(t) {
                        Some(d) => Node::Icon(d, size - 2.0, Ink::Corona),
                        None => Node::Picture { key: t.key.clone(), size: [size, size], round: 0.0, or: "AppWindow" },
                    };
                    let bead = if t.open.is_empty() { Node::Space(3.0) } else if on { Node::Dash(14.0, Ink::Corona) } else { Node::Dash(5.0, Ink::Muted) };
                    button(Act::App(n), &t.name, on, pad([7.0, 6.0, 7.0, 2.0], Node::Col(3.0, vec![face, bead])))
                }).collect();
                if l.is_empty() {
                    return None;
                }
                Node::Row(4.0, l)
            }
            _ => return None,
        })
    }
    pub fn is_front(&self, t: &Tile) -> bool {
        self.front.as_ref().is_some_and(|f| t.open.iter().any(|w| w.0 == f.h))
    }
    fn drawn(&self, t: &Tile) -> Option<&'static str> {
        super::apps::drawing(&t.exe).filter(|_| self.config.tinted)
    }
    fn hour(&self, t: Time) -> String {
        if self.config.custom.half_day { format!("{}:{:02} {}", (t.hour + 11) % 12 + 1, t.minute, if t.hour < 12 { "AM" } else { "PM" }) } else { format!("{:02}:{:02}", t.hour, t.minute) }
    }
    fn short_date(&self) -> String {
        const D: [[&str; 7]; 2] = [["dom", "seg", "ter", "qua", "qui", "sex", "sáb"], ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]];
        const M: [[&str; 12]; 2] = [["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"], ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]];
        let (l, t) = (self.lang as usize, self.time);
        format!("{} {} {}", D[l][usize::from(t.week) % 7], t.day, M[l][usize::from(t.month.max(1) - 1) % 12])
    }
    fn long_date(&self) -> String {
        const D: [[&str; 7]; 2] = [["domingo", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado"], ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]];
        const M: [[&str; 12]; 2] = [["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"], ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"]];
        let t = self.time;
        let (d, m) = (D[self.lang as usize][usize::from(t.week) % 7], M[self.lang as usize][usize::from(t.month.max(1) - 1) % 12]);
        if self.lang == Lang::Pt { format!("{d}, {} de {m}", t.day) } else { format!("{d}, {m} {}", t.day) }
    }

    // ------------------------------------------------------------ the dock
    fn dock(&self, s: &Surface, w: f32, h: f32, hot: Lit, hits: &mut Vec<Hit<Act>>) {
        let k = &self.kit;
        let icon = self.dock_icon(s, w);
        let (rest, wide) = self.rest(s, icon);
        let left = (w - wide) / 2.0;
        let spots = self.spots(s);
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
        let down = self.wave.away * (tall + s.float + 4.0);
        let base = h - s.float + down;
        let from = left - before;
        let panel = [from, base - tall, from + wide + total, base];
        let (c, a) = fill(&s.fill).map_or((k.ink(Ink::Panel), 0.82), |(n, a)| (k.named(n), a));
        k.fill(panel, s.icon * 0.42, c, a);
        k.edge(panel, s.icon * 0.42, k.ink(Ink::Line), 1.0);
        let (mut x, mut label) = (from + 12.0, None);
        for ((_, w), (g, p)) in rest.iter().zip(sizes.iter().zip(&spots)) {
            let size = w * g;
            if *p == Spot::Line {
                k.fill([x + 3.0, base - tall + 14.0, x + 4.0, base - 16.0], 0.0, k.ink(Ink::Line), 1.0);
                x += w + 8.0;
                continue;
            }
            let at = [x, base - 11.0 - size, x + size, base - 11.0];
            let (act, tip, draw, tile) = match p {
                Spot::Launcher => (Act::Start, self.tx("Iniciar", "Start").to_string(), Some("LayoutGrid"), None),
                Spot::Bin => (Act::Bin, self.tx("Lixeira", "Recycle Bin").to_string(), Some("Trash2"), None),
                Spot::App(n) => (Act::App(*n), self.tiles[*n].name.clone(), self.drawn(&self.tiles[*n]), Some(&self.tiles[*n])),
                Spot::Line => unreachable!("drawn above"),
            };
            if hot.last().is_some_and(|l| l.0 == hits.len()) {
                label = Some((x + size / 2.0, at[1], tip.clone()));
            }
            // down to the very edge of the screen: the mouse needs no aim
            hits.push(Hit { at: [x - 4.0, at[1], x + size + 4.0, h], act, tip });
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
                for i in 0..n as usize {
                    k.dot([c[0] + (i as f32 - (n - 1.0) / 2.0) * 6.0, base - 5.5], if front { 2.5 } else { 2.0 }, k.ink(if front { Ink::Corona } else { Ink::Muted }), 1.0);
                }
            }
            x += size + 8.0;
        }
        if let Some((x, y, t)) = label {
            let tw = k.wide(&t, Face::Medium, 12.0)[0] + 20.0;
            let l = (x - tw / 2.0).clamp(0.0, (w - tw).max(0.0));
            let b = [l, y - 34.0, l + tw, y - 9.0];
            // from one icon to the next the name stays lit
            let a = hot.iter().map(|l| l.1).sum::<f32>().min(1.0) * ((up - 0.25) / 0.5).clamp(0.0, 1.0);
            k.fill(b, 8.0, k.ink(Ink::Panel), 0.97 * a);
            k.edge(b, 8.0, k.ink(Ink::Line), a);
            let c = k.ink(Ink::Strong);
            k.text(&t, Face::Medium, 12.0, D2D1_COLOR_F { a: c.a * a, ..c }, [b[0], b[1] + 4.5, b[2], b[3]], Side::Center);
        }
    }
    /// Which of the pinned programs is at `x` of a dock at rest.
    pub fn pin_at(&self, s: &Surface, w: f32, x: f32) -> usize {
        let icon = self.dock_icon(s, w);
        let (rest, wide) = self.rest(s, icon);
        let left = (w - wide) / 2.0;
        let pins: Vec<_> = self.spots(s).into_iter().zip(rest).filter(|(p, _)| matches!(p, Spot::App(n) if self.tiles[*n].pinned)).collect();
        pins.iter().filter(|(_, (at, w))| left + at + w < x).count().min(pins.len().saturating_sub(1))
    }
    /// Where the panel of a dock at rest is inside its window: only there does the mouse count.
    pub fn dock_box(&self, s: &Surface, w: f32, h: f32) -> Box4 {
        let icon = self.dock_icon(s, w);
        let wide = self.rest(s, icon).1;
        [(w - wide) / 2.0, h - s.float - icon - 22.0, (w + wide) / 2.0, h]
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
    fn widget(&self, w: &Widget, news: &News) -> Node<Act> {
        let body = |l| pad([16.0, 14.0, 16.0, 14.0], Node::Col(8.0, l));
        let row = |act: Act, tip: &str, l: Vec<Node<Act>>| button(act, tip, false, pad([0.0, 7.0, 0.0, 7.0], Node::Row(10.0, l)));
        let percent = |v: f32| format!("{:.0}%", v * 100.0);
        if player(w) {
            return self.player(w, news);
        }
        match w.what.as_str() {
            "repos" => {
                let l = news.repos.iter().take(w.number("show", 3)).map(|r| {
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
                body(vec![self.head("Route", self.tx("Repositórios", "Repositories"), if n > 0 { self.tx("{n} recentes", "{n} recent").replace("{n}", &n.to_string()) } else { String::new() }), self.rows(l, self.tx("Nenhum projeto com Git encontrado", "No project with Git found"))])
            }
            "ports" => {
                let l = news.ports.iter().take(w.number("show", 4)).map(|(n, p)| row(Act::Open(format!("http://localhost:{p}"), String::new()), self.tx("Abrir no navegador", "Open in the browser"), vec![grown(text(n, Face::Medium, 13.0, Ink::Text)), text(p.to_string(), Face::Mono, 12.0, Ink::Muted)])).collect();
                body(vec![self.head("Plug", self.tx("Portas em uso", "Ports in use"), "localhost".into()), self.rows(l, self.tx("Nenhum servidor aberto", "No server open"))])
            }
            "machine" => {
                let m = &news.machine;
                let ring = |v: f32, n: &str| Node::Ring { of: v, size: 76.0, text: percent(v), name: n.into() };
                let mut l = vec![ring(m.cpu, "CPU")];
                l.extend(m.gpu.as_ref().map(|g| ring(g.busy, "GPU")));
                l.push(ring(m.ram, "RAM"));
                let heat = m.gpu.as_ref().and_then(|g| g.heat).map_or(String::new(), |t| format!("GPU {t} °C"));
                body(vec![self.head("Cpu", self.tx("Este PC", "This PC"), heat), pad([0.0, 4.0, 0.0, 0.0], Node::Even(8.0, l))])
            }
            "gpu" => {
                let Some(g) = &news.machine.gpu else { return body(vec![self.head("Gpu", self.tx("Placa de vídeo", "Graphics card"), String::new()), self.rows(vec![], self.tx("O Windows não informou a placa", "Windows did not tell about the card"))]) };
                let gb = |b: u64| format!("{:.1}", b as f64 / 1_073_741_824.0).replace('.', self.tx(",", "."));
                let fact = |v: String, n: &str| Node::Col(1.0, vec![text(v, Face::Mono, 15.0, Ink::Text), text(n, Face::Text, 11.5, Ink::Muted)]);
                let mut l = vec![fact(percent(g.busy), self.tx("uso", "use")), fact(format!("{} GB", gb(g.memory.0)), self.tx("memória", "memory"))];
                l.extend(g.power.map(|p| fact(format!("{p}%"), self.tx("energia", "power"))));
                l.extend(g.fan.map(|f| fact(f.to_string(), "rpm")));
                let big = g.heat.map_or(percent(g.busy), |t| format!("{t} °C"));
                body(vec![self.head("Gpu", self.tx("Placa de vídeo", "Graphics card"), g.name.clone()), Node::Row(8.0, vec![text(big, Face::Mono, 32.0, Ink::Strong)]), Node::Even(8.0, l), pad([0.0, 4.0, 0.0, 2.0], Node::Progress(if g.memory.1 > 0 { g.memory.0 as f32 / g.memory.1 as f32 } else { 0.0 }))])
            }
            "clips-text" => {
                let l = self.clips.iter().take(w.number("show", 3)).enumerate().map(|(n, t)| row(Act::Copy(n), self.tx("Copiar de novo", "Copy again"), vec![grown(text(t.split_whitespace().collect::<Vec<_>>().join(" "), Face::Mono, 12.0, Ink::Text))])).collect::<Vec<_>>();
                let n = l.len();
                body(vec![self.head("Clipboard", self.tx("Copiados", "Copied"), if n > 0 { self.tx("{n} últimos", "last {n}").replace("{n}", &n.to_string()) } else { String::new() }), self.rows(l, self.tx("O texto que você copiar aparece aqui", "The text you copy shows up here"))])
            }
            "library" => {
                let n = w.number("show", 4);
                let mut l: Vec<_> = news.games.iter().take(n).enumerate().map(|(i, g)| Node::Button { act: Act::Game(i), tip: g.name.clone(), on: false, round: 8.0, kid: Box::new(Node::Picture { key: format!("game:{}", g.cover.display()), size: [0.0, 92.0], round: 8.0, or: "Gamepad2" }) }).collect();
                if l.is_empty() {
                    return body(vec![self.head("Gamepad2", self.tx("Continuar jogando", "Keep playing"), String::new()), self.rows(vec![], self.tx("Os jogos da biblioteca do DarkHub aparecem aqui", "The games of the DarkHub library show up here"))]);
                }
                while l.len() < n {
                    l.push(Node::Space(1.0));
                }
                body(vec![self.head("Gamepad2", self.tx("Continuar jogando", "Keep playing"), String::new()), Node::Even(8.0, l)])
            }
            "last-session" => {
                let Some(p) = &news.played else { return body(vec![self.head("Trophy", self.tx("Última sessão", "Last session"), String::new()), self.rows(vec![], self.tx("Jogue pelo DarkHub para contar o tempo", "Play through DarkHub to count the time"))]) };
                body(vec![
                    self.head("Trophy", self.tx("Última sessão", "Last session"), feed::ago(feed::now() - p.start, self.lang)),
                    text(&p.name, Face::Medium, 13.0, Ink::Text),
                    Node::Row(8.0, vec![text(feed::time(p.seconds), Face::Mono, 26.0, Ink::Strong)]),
                    text(self.tx("{t} nos últimos 7 dias", "{t} in the last 7 days").replace("{t}", &feed::time(p.week)), Face::Text, 12.0, Ink::Muted),
                ])
            }
            _ => Node::Space(0.0),
        }
    }
    fn player(&self, w: &Widget, news: &News) -> Node<Act> {
        let empty = feed::Song::default();
        let s = news.song.as_ref().unwrap_or(&empty);
        let key = |p: Press, i: &'static str, tip: &str| Node::Button { act: Act::Press(p), tip: tip.into(), on: false, round: 8.0, kid: Box::new(pad([8.0; 4], Node::Icon(i, 16.0, Ink::Text))) };
        let mut l = vec![Node::Row(12.0, vec![
            Node::Picture { key: "cover".into(), size: [46.0, 46.0], round: 8.0, or: "Music" },
            grown(Node::Col(1.0, vec![text(&s.title, Face::Strong, 13.0, Ink::Strong), text(&s.artist, Face::Text, 12.0, Ink::Muted)])),
            key(Press::Back, "ChevronLeft", self.tx("Anterior", "Previous")),
            if s.playing { key(Press::Toggle, "Pause", self.tx("Pausar", "Pause")) } else { key(Press::Toggle, "PlayFill", self.tx("Tocar", "Play")) },
            key(Press::Next, "ChevronRight", self.tx("Próxima", "Next")),
        ])];
        if w.flag("visualizer") {
            let n = w.number("bars", 48);
            l.push(Node::Bars { tall: 30.0, of: (0..n).map(|i| news.sound.get(i * news.sound.len().max(1) / n.max(1)).copied().unwrap_or(0.0)).collect() });
        }
        l.push(Node::Progress(if s.long > 0.0 { s.now() / s.long } else { 0.0 }));
        pad([16.0, 14.0, 16.0, 14.0], Node::Col(10.0, l))
    }

    // ------------------------------------------------------- the Start menu
    /// Programs or answers in each line of what is shown now.
    pub fn columns(&self) -> usize {
        if !self.typed.query.is_empty() { 1 } else if self.typed.all { 2 } else { TILES }
    }
    fn lines(&self, h: f32) -> usize {
        // the search above, the line of names under it and the foot
        let room = h - 72.0 - 56.0;
        if !self.typed.query.is_empty() { (room / 46.0) as usize } else if self.typed.all { ((room - 34.0) / LINE) as usize } else { ((room - 34.0) / TILE) as usize }
    }
    /// The programs that are seen in a menu this tall.
    pub fn shown(&self, h: f32) -> Vec<usize> {
        let n = self.lines(h) * self.columns();
        if !self.typed.query.is_empty() {
            self.found(h).iter().filter_map(|f| f.app).collect()
        } else if self.typed.all {
            (0..self.apps.len()).skip(self.typed.skip * 2).take(n).collect()
        } else {
            start::first(&self.apps, &self.memory, n)
        }
    }
    /// How far the list of all of them goes down.
    pub fn deepest(&self, h: f32) -> usize {
        self.apps.len().div_ceil(2).saturating_sub(self.lines(h))
    }
    fn found(&self, h: f32) -> Vec<Found> {
        start::search(&self.apps, &self.memory, &self.typed.query, self.lang, self.lines(h))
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
        let typed = if q.is_empty() { vec![caret(), grown(text(self.tx("Procurar programas, ajustes e arquivos", "Look for programs, settings and files"), Face::Text, 14.0, Ink::Muted))] } else { vec![text(q, Face::Medium, 14.0, Ink::Strong), caret()] };
        let field = Node::Block(Ink::Raised, 10.0, Box::new(pad([14.0, 0.0, 14.0, 0.0], Node::Row(10.0, vec![Node::Icon("Search", 16.0, Ink::Muted), grown(Node::Row(2.0, typed))]))));
        k.put(&field, [16.0, 16.0, w - 16.0, 56.0], &[], &mut vec![]);
        let (top, foot) = (72.0, h - 56.0);
        if q.is_empty() {
            let all = self.typed.all;
            let name = if all { self.tx("Todos os programas", "All programs") } else { self.tx("Fixos e mais usados", "Pinned and most used") };
            let other = if all { ("ChevronLeft", self.tx("Voltar", "Back")) } else { ("ChevronRight", self.tx("Todos os programas", "All programs")) };
            let side = button(Act::AllApps(!all), "", false, pad([10.0, 5.0, 8.0, 5.0], Node::Row(5.0, vec![text(other.1, Face::Medium, 12.5, Ink::Text), Node::Icon(other.0, 13.0, Ink::Muted)])));
            k.put(&Node::Row(8.0, vec![grown(text(name, Face::Strong, 13.0, Ink::Strong)), side]), [22.0, top, w - 18.0, top + 28.0], hot, hits);
            let mut y = top + 34.0;
            let l = self.shown(h);
            if l.is_empty() {
                k.text(self.tx("Lendo os programas deste PC", "Reading the programs of this PC"), Face::Text, 13.0, k.ink(Ink::Muted), [0.0, y + 60.0, w, h], Side::Center);
            }
            for r in l.chunks(self.columns()) {
                let tall = if all { LINE } else { TILE };
                let mut row: Vec<_> = r.iter().map(|n| {
                    let a = &self.apps[*n];
                    let kid = if all {
                        pad([10.0, 6.0, 10.0, 6.0], Node::Row(12.0, vec![self.app_icon(a, 28.0), grown(text(&a.name, Face::Text, 13.0, Ink::Text))]))
                    } else {
                        pad([6.0, 10.0, 6.0, 0.0], Node::Col(8.0, vec![Node::Row(0.0, vec![grown(Node::Space(0.0)), self.app_icon(a, 40.0), grown(Node::Space(0.0))]), Node::Text(a.name.clone(), Face::Text, 12.0, Ink::Text, Side::Center)]))
                    };
                    Node::Button { act: Act::Launch(a.id.clone()), tip: a.name.clone(), on: false, round: 10.0, kid: Box::new(kid) }
                }).collect();
                while row.len() < self.columns() {
                    row.push(Node::Space(0.0));
                }
                k.put(&Node::Even(4.0, row), [14.0, y, w - 14.0, y + tall - 2.0], hot, hits);
                y += tall;
            }
            let deep = self.deepest(h);
            if all && deep > 0 {
                let (from, room) = (top + 34.0, foot - top - 40.0);
                let part = (self.lines(h) as f32 / self.apps.len().div_ceil(2) as f32).max(0.08) * room;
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
        let mut l = vec![
            button(Act::Open("ms-settings:yourinfo".into(), String::new()), self.tx("Sua conta", "Your account"), false, pad([10.0, 8.0, 12.0, 8.0], Node::Row(9.0, vec![Node::Icon("User", 16.0, Ink::Muted), text(&self.user, Face::Medium, 13.0, Ink::Text)]))),
            grown(Node::Space(0.0)),
        ];
        l.push(key(Act::Hub, "DarkHubMark", "DarkHub"));
        l.push(key(Act::Open("shell:Personal".into(), String::new()), "FileText", self.tx("Documentos", "Documents")));
        l.push(key(Act::Open("shell:Downloads".into(), String::new()), "Download", self.tx("Downloads", "Downloads")));
        l.push(key(Act::Open("ms-settings:".into(), String::new()), "Settings", self.tx("Configurações", "Settings")));
        l.push(key(Act::Energy, "Power", self.tx("Energia", "Power")));
        k.put(&Node::Row(2.0, l), [12.0, foot + 1.0, w - 12.0, h], hot, hits);
    }

    // --------------------------------------------------------------- menus
    pub fn popped(&self) -> Option<Node<Act>> {
        Some(match self.pop.as_ref()? {
            Pop::Start => return None,
            Pop::Menu(l) => self.menu(l, 0),
            Pop::Tray => {
                let l: Vec<_> = self.icons.iter().filter(|i| !i.hidden).collect();
                if l.is_empty() {
                    return Some(pad([16.0, 12.0, 16.0, 12.0], text(self.tx("Nenhum programa perto do relógio", "No program near the clock"), Face::Text, 12.5, Ink::Muted)));
                }
                pad([8.0; 4], Node::Col(2.0, l.chunks(5).map(|r| Node::Row(2.0, r.iter().map(|i| button(Act::Icon(i.owner, i.id), &i.tip, false, pad([10.0; 4], Node::Picture { key: format!("tray:{}", i.stamp), size: [18.0, 18.0], round: 0.0, or: "AppWindow" }))).collect())).collect()))
            }
            Pop::Windows(l) => pad([8.0; 4], Node::Row(8.0, l.iter().take(6).map(|(h, t)| {
                let title = Node::Row(4.0, vec![grown(text(t, Face::Text, 12.0, Ink::Text)), button(Act::Shut(*h), "", false, pad([5.0; 4], Node::Icon("X", 11.0, Ink::Muted)))]);
                Node::Button { act: Act::Window(*h), tip: String::new(), on: false, round: 9.0, kid: Box::new(pad([6.0; 4], Node::Fix(THUMB[0], Box::new(Node::Col(4.0, vec![title, Node::Picture { key: String::new(), size: THUMB, round: 4.0, or: "AppWindow" }]))))) }
            }).collect())),
        })
    }
    /// `level`: how many menus are before this one.
    fn menu(&self, l: &[Item], level: usize) -> Node<Act> {
        pad([6.0; 4], Node::Col(1.0, l.iter().map(|i| {
            if i.text.is_empty() {
                return pad([8.0, 4.0, 8.0, 4.0], Node::Rule);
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
            let line = pad([10.0, 7.0, 10.0, 7.0], Node::Row(10.0, row));
            match &i.act {
                Some(a) => button(a.clone(), "", open, line),
                None => line,
            }
        }).collect()))
    }
    fn menu_size(&self, l: &[Item]) -> [f32; 2] {
        let wide = |s: &str, size| if s.is_empty() { 0.0 } else { self.kit.wide(s, Face::Text, size)[0] };
        let w = l.iter().map(|i| wide(&i.text, 13.0) + if i.hint.is_empty() { 0.0 } else { wide(i.hint, 11.5) + 22.0 } + if matches!(i.act, Some(Act::Sub(_))) { 27.0 } else { 0.0 }).fold(120.0, f32::max).min(420.0) + 62.0;
        [w.ceil(), self.kit.size(&self.menu(l, 0), w)[1].ceil()]
    }
    pub fn sub_size(&self, key: &str) -> [f32; 2] {
        self.menu_size(&self.kids(key))
    }
    /// The menu of the desktop: what the one of Windows has, and what is ours.
    pub fn desk_items(&self, paste: bool, code: bool, hub: bool) -> Vec<Item> {
        let line = Item::default;
        let i = |icon, pt, en, act| Item::from((icon, self.tx(pt, en).to_string(), act));
        let sub = |s: &str| Act::Sub(s.into());
        let set = |l: &mut Vec<Item>| if self.config.widgets && self.theme.profiles.len() > 1 {
            l.push(i("LayoutTemplate", "Conjunto de widgets", "Set of widgets", sub("sets")));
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
                let l: Vec<Item> = self.games.iter().enumerate().map(|(n, (name, face))| Item { icon: "Gamepad2", face: Some(face.clone()).filter(|f| self.kit.pictures.borrow().contains_key(f)), text: name.clone(), hint: "", act: Some(if first == "boost" { Act::Boost(n) } else { Act::Game(n) }) }).collect();
                if l.is_empty() { vec![Item::from(("LibraryBig", self.tx("Escolher jogos na biblioteca", "Choose games in the library").to_string(), Act::Order("page.library".into())))] } else { l }
            }
            "with" => {
                let p = &self.config.play;
                let w = |on: bool, pt, en, a| Item::from((if on { "Check" } else { "" }, self.tx(pt, en).to_string(), Act::With(a)));
                let mut l = vec![
                    w(p.windows, "Preparar o Windows (energia, prioridade, GPU)", "Ready Windows (power, priority, GPU)", With::Windows), w(p.latency, "Ultra Low Latency", "Ultra Low Latency", With::Latency),
                    w(p.overlay, "Overlay com FPS e temperaturas", "Overlay with FPS and temperatures", With::Overlay), w(p.clips, "Guardar os últimos minutos em clipe", "Keep the last minutes as a clip", With::Clips), line(),
                    w(p.fps == 0, "Sem limite de FPS", "No FPS limit", With::Fps(0)),
                ];
                l.extend(LIMITS.iter().map(|f| Item::from((if p.fps == *f { "Check" } else { "" }, format!("{} {f} FPS", self.tx("Travar em", "Lock at")), Act::With(With::Fps(*f))))));
                l
            }
            "now" => [("overlay", "Overlay com FPS e temperaturas", "Overlay with FPS and temperatures"), ("darkpacer", "Limite de FPS do DarkPacer", "FPS limit of DarkPacer"), ("ultra-latency", "Ultra Low Latency", "Ultra Low Latency"), ("clips", "Clipe dos últimos minutos", "Clip of the last minutes")]
                .into_iter().map(|(id, pt, en)| Item::from((if self.desk.hub.iter().any(|h| h == id) { "Check" } else { "" }, self.tx(pt, en).to_string(), Act::Order(format!("flip.{id}"))))).collect(),
            "repos" => {
                let l: Vec<Item> = self.repos.iter().enumerate().map(|(n, name)| Item::from(("Route", name.clone(), Act::Repo(n)))).collect();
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
    /// `room`: the height there is for it.
    pub fn pop_size(&self, room: f32) -> [f32; 2] {
        if matches!(self.pop, Some(Pop::Start)) {
            return [START[0], START[1].min(room)];
        }
        let max = match &self.pop {
            Some(Pop::Menu(l)) => return self.menu_size(l),
            Some(Pop::Windows(l)) => l.len().min(6) as f32 * (THUMB[0] + 20.0) + 8.0,
            _ => 420.0,
        };
        self.popped().map_or([10.0, 10.0], |n| {
            let [w, h] = self.kit.size(&n, max);
            [w.ceil(), h.ceil()]
        })
    }
}
pub fn player(w: &Widget) -> bool {
    w.what == "player" || w.script.rsplit('/').next() == Some("player.luau")
}
/// The drawings that a theme may ask for by name.
fn drawing(name: &str) -> &'static str {
    ["Code", "Gamepad2", "Moon", "Music", "Coffee", "Palette", "Film", "Star", "Heart", "Zap", "Rocket", "Flame", "Leaf", "Monitor", "Mic", "Camera"].into_iter().find(|n| *n == name).unwrap_or("Star")
}

/// A desktop of nobody, for the pictures.
pub fn sample(kit: Kit, theme: Theme, mut config: Config, lang: Lang) -> View {
    config.widgets = true;
    config.tinted = true;
    let clips = ["cargo test --workspace", "oklch(0.925 0.029 88)", "https://docs.rs/windows"].map(String::from).into();
    View { kit, theme, config, lang, memory: Memory { lyrics: Some(true), ..Default::default() }, tiles: vec![], front: None, pc: Pc { sound: true, volume: 0.42, net: 1, bin: true, ..Default::default() }, time: Time { year: 2026, month: 12, week: 2, day: 29, hour: 11, minute: 3 }, clips, names: HashMap::new(), lost: Default::default(), wave: Wave::default(), pop: None, subs: vec![], desk: Default::default(), games: vec![], repos: vec![], icons: vec![], tip: String::new(), aside: 0.0, apps: start::sample(), typed: Typed::default(), user: "Eclipse".into() }
}
pub fn sample_news() -> News {
    let r = |name: &str, branch: &str, changed, ahead| feed::Repo { name: name.into(), branch: branch.into(), changed: Some(changed), ahead, ..Default::default() };
    let g = |name: &str| feed::Game { name: name.into(), open: ("x".into(), String::new()), ..Default::default() };
    News {
        machine: feed::Machine { cpu: 0.23, ram: 0.54, gpu: Some(feed::Card { name: "GeForce RTX 5060".into(), busy: 0.08, memory: (2_400_000_000, 8_589_934_592), heat: Some(61), fan: Some(1240), power: Some(18) }) },
        ports: vec![("node".into(), 5173), ("postgres".into(), 5432), ("python".into(), 8080)],
        repos: vec![r("darkhub-suite", "rust", 2, 0), r("rizetune", "main", 0, 0), r("meu-jogo", "feat/mapa", 1, 3)],
        games: vec![g("Hades"), g("Rust"), g("Terraria")],
        played: Some(feed::Played { name: "Hades".into(), start: feed::now() - 90_000_000, seconds: 6300, week: 31_000 }),
        song: Some(feed::Song { title: "Linha por linha".into(), artist: "Música de exemplo".into(), playing: true, at: 52.0, long: 186.0, words: vec![(50.0, "Um anel de luz no vidro da janela".into()), (56.0, "Compila a noite, linha por linha".into())], ..Default::default() }),
        cover: None,
        sound: (0..48).map(|i| 0.25 + 0.5 * ((i as f32 * 0.7).sin() * (i as f32 * 0.23).cos()).abs() * (1.0 - i as f32 / 70.0)).collect(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_drawing_of_the_menus_is_there() {
        // an icon that is not there is only an empty place, and nobody would say so
        let all: std::collections::HashMap<String, String> = serde_json::from_str(include_str!("../../../../core/assets/icons.json")).unwrap();
        let me = include_str!("view.rs");
        let part = |from, to| &me[me.find(from).unwrap()..me.find(to).unwrap()];
        let menus = [part("pub fn app_items", "pub fn make_tiles"), part("pub fn desk_items", "fn last(&self)")].concat();
        let mut seen = 0;
        for l in [" i(\"", "from((\"", "icon: \""].iter().flat_map(|k| menus.split(k).skip(1)) {
            let n = l.split('"').next().unwrap();
            assert!(n.is_empty() || all.contains_key(n), "{n}");
            seen += 1;
        }
        assert!(seen > 20);
    }
}
