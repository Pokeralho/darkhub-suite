//! What the person changes over a theme: sizes, places, light, what is on the bar and which widgets there are. A number out of
//! its place is brought back to it, so a file written by hand breaks nothing.
use crate::files::Config;
use crate::games::{COUNT, Games, Size};
use crate::shell::{Edge, Item, Kind, Layout, On, Surface, WIDGETS, Widget, single};
use crate::sections::{self, Section};
use crate::theme::Theme;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

/// How far each number goes. The page has the same ones.
pub const RING: RangeInclusive<f32> = 0.6..=1.5;
pub const LINES: RangeInclusive<f32> = 0.0..=1.6;
pub const BAR: RangeInclusive<f32> = 0.8..=1.5;
pub const DOCK: RangeInclusive<f32> = 0.65..=1.4;
pub const GROW: RangeInclusive<f32> = 1.0..=1.8;
pub const WIDGET: RangeInclusive<f32> = 0.8..=1.4;
pub const COLUMNS: RangeInclusive<u32> = 5..=9;
pub const LINES_OF: RangeInclusive<u32> = 3..=6;
/// Nothing else opens the menu and the programs.
pub const NEEDED: [&str; 3] = ["launcher", "pinned", "running"];
/// What may leave the bar and the dock. The programs and the button of the menu may not: nothing else opens them.
pub const HIDES: [&str; 11] = ["mark", "active-app", "profiles", "tray", "media-mini", "network", "volume", "battery", "clock", "notifications", "recycle-bin"];

/// Where the hour is written inside the ring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Clock {
    #[default]
    Main,
    All,
    Off,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Custom {
    /// The size of the ring, in times of the one of the theme, and where it is on every monitor.
    pub ring: f32,
    pub place: Option<[f32; 2]>,
    /// How strong the lines answer to the sound.
    pub lines: f32,
    pub clock: Clock,
    /// 3:05 PM and not 15:05.
    pub half_day: bool,

    pub bar_size: f32,
    /// How much of what is behind it a bar hides. None: as the theme says.
    pub bar_fill: Option<f32>,
    pub bar_main: bool,
    /// The only bar stands at the top.
    pub bar_top: bool,
    /// The programs are in the middle of the only bar.
    pub bar_center: bool,
    pub hide: Vec<String>,

    pub dock_size: f32,
    pub dock_grow: Option<f32>,
    pub dock_fill: Option<f32>,
    pub dock_all: bool,

    /// Profile, widget and its side: `left`, `right`, `bottom`, or nothing when it is not there. A profile that is not here is as in the theme.
    pub widgets: BTreeMap<String, BTreeMap<String, String>>,
    pub widget_size: f32,
    pub widget_fill: Option<f32>,
    /// The widget of games.
    pub games: crate::games::Games,

    /// The sets of widgets as the person made them, with everything that is in each. Empty: the ones of the theme, with what
    /// `widgets` changes in them. `own` fills it.
    pub sections: Vec<Section>,
    /// The order of what is on a bar or on a dock, by `surface/group`: `top/start`, `dock/items`, `single/end`…
    pub items: BTreeMap<String, Vec<String>>,
    /// The edge of the dock. None: as in the theme.
    pub dock_side: Option<Edge>,
    /// Of our Start menu: programs side by side, and lines of them.
    pub start_size: Option<[u32; 2]>,
}
impl Default for Custom {
    fn default() -> Self {
        Self {
            ring: 1.0, place: None, lines: 1.0, clock: Clock::Main, half_day: false,
            bar_size: 1.0, bar_fill: None, bar_main: false, bar_top: false, bar_center: false, hide: vec![],
            dock_size: 1.0, dock_grow: None, dock_fill: None, dock_all: false,
            widgets: BTreeMap::new(), widget_size: 1.0, widget_fill: None, games: Default::default(),
            sections: vec![], items: BTreeMap::new(), dock_side: None, start_size: None,
        }
    }
}
/// Where a widget begins so as not to be over the ring: where it was, or under it.
pub fn past(ring: [f32; 4], at: [f32; 4]) -> f32 {
    let over = at[0] < ring[2] && at[2] > ring[0] && at[1] < ring[3] && at[3] > ring[1];
    if over { ring[3] + (ring[3] - ring[1]) * 0.08 } else { at[1] }
}
fn within(v: f32, r: &RangeInclusive<f32>) -> f32 {
    if v.is_finite() { v.clamp(*r.start(), *r.end()) } else { 1.0 }
}
fn light(fill: &mut String, a: Option<f32>) {
    if let Some(a) = a {
        *fill = format!("{}/{:.2}", fill.split('/').next().unwrap_or("panel"), within(a, &(0.0..=1.0)));
    }
}
impl Custom {
    /// What changes the drawing itself: another one is another picture. Empty: nothing.
    pub fn drawing(&self) -> String {
        if self.ring == 1.0 && self.place.is_none() { String::new() } else { format!("{:.3} {:?}", self.ring, self.place) }
    }
    /// The picture and the widgets. The bars are asked for with `surfaces`.
    pub fn theme(&self, t: &mut Theme) {
        let w = &mut t.wallpaper;
        let was = w.place.radius;
        w.place.radius = (was * within(self.ring, &RING)).clamp(0.05, 0.3);
        if w.live.reach > 0.0 {
            // the lines begin further away from the middle, and are as long as before
            w.live.reach = (w.live.reach + (w.place.radius - was) * 1.2).clamp(0.05, 2.0);
        }
        if let Some(p) = self.place {
            let p = p.map(|x| if x.is_finite() { x.clamp(0.1, 0.9) } else { 0.5 });
            (w.place.landscape, w.place.portrait) = (p, p);
        }
        w.live.lines = within(self.lines, &LINES);
        if !self.sections.is_empty() {
            t.profiles = self.sections.iter().take(sections::MOST).map(|s| s.profile(t)).collect();
            return;
        }
        for p in &mut t.profiles {
            if let Some(chosen) = self.chosen(&p.id) {
                let had = std::mem::take(&mut p.widgets);
                p.widgets = WIDGETS.iter().filter_map(|name| {
                    let side = chosen.get(*name).filter(|s| ["left", "right", "bottom"].contains(&s.as_str()))?;
                    // the player only has a place at the bottom, and the others only at the sides
                    let side = if *name == "player" { "bottom" } else if side == "bottom" { "left" } else { side };
                    let mut w = had.iter().find(|w| w.name() == *name).cloned().unwrap_or_else(|| Widget::plain(name));
                    w.at = side.into();
                    Some(w)
                }).collect();
            }
        }
    }
    /// The sets of widgets as they are on the desktop. `t`: the theme with nothing of the person in it.
    pub fn all(&self, t: &Theme) -> Vec<Section> {
        if !self.sections.is_empty() {
            return self.sections.clone();
        }
        let mut t = t.clone();
        self.theme(&mut t);
        t.profiles.into_iter().map(Section::of).collect()
    }
    /// The same, to be changed: from here on they are of the person, also the ones chosen by their sides until 1.2.
    pub fn own(&mut self, t: &Theme) -> &mut Vec<Section> {
        if self.sections.is_empty() {
            self.sections = self.all(t);
            self.widgets.clear();
        }
        &mut self.sections
    }
    /// What one widget of games shows: what was chosen for it, and for the rest what was chosen for all of them.
    pub fn games_of(&self, w: &Widget) -> Games {
        let mut g = self.games.clone();
        let text = |k: &str| w.props.get(k).and_then(|v| v.as_str());
        match text("size") {
            Some("small") => g.size = Size::Small,
            Some("medium") => g.size = Size::Medium,
            Some("large") => g.size = Size::Large,
            _ => {}
        }
        if let Some(only) = w.props.get("only").and_then(|v| v.as_bool()) {
            g.only = only;
        }
        g.count = Some(w.props.get("count").and_then(|v| v.as_u64()).map_or_else(|| g.many(w.number("show", 4)), |n| (n as usize).clamp(*COUNT.start(), *COUNT.end())));
        g
    }
    /// What is chosen for all the widgets of games counts for all of them again.
    pub fn games_alike(&mut self) {
        for w in self.sections.iter_mut().flat_map(|s| &mut s.widgets).filter(|w| w.what == "library") {
            w.props.retain(|k, _| !["size", "count", "only"].contains(&k.as_str()));
        }
    }
    /// Programs side by side and lines of them in our Start menu.
    pub fn start_size(&self) -> [u32; 2] {
        self.start_size.map_or([6, 4], |[w, h]| [w.clamp(*COLUMNS.start(), *COLUMNS.end()), h.clamp(*LINES_OF.start(), *LINES_OF.end())])
    }
    fn chosen(&self, profile: &str) -> Option<&BTreeMap<String, String>> {
        // until 1.2.0 the page wrote `focus`, and no profile has that name
        self.widgets.get(profile).or_else(|| self.widgets.get("focus").filter(|_| profile == "calm"))
    }
    /// The side of a widget now: of the person, or of the theme.
    pub fn side(&self, t: &Theme, profile: &str, name: &str) -> String {
        if let Some(l) = self.chosen(profile) {
            return l.get(name).cloned().unwrap_or_default();
        }
        let p = t.profiles.iter().find(|p| p.id == profile);
        p.and_then(|p| p.widgets.iter().find(|w| w.name() == name)).map_or(String::new(), |w| w.at.split(' ').next().unwrap_or("left").into())
    }
    /// Every widget of the profile is written down, or the ones that were not touched would leave.
    pub fn put(&mut self, t: &Theme, profile: &str, name: &str, side: &str) {
        let mut all: BTreeMap<String, String> = WIDGETS.iter().map(|w| ((*w).to_string(), self.side(t, profile, w))).collect();
        all.insert(name.into(), side.into());
        self.widgets.insert(profile.into(), all);
        if profile == "calm" {
            self.widgets.remove("focus");
        }
    }
    /// The bars and the dock of a layout, as the person wants them.
    pub fn surfaces(&self, layout: Layout, theme: &[Surface]) -> Vec<Surface> {
        let mut l = match layout {
            Layout::Theme => theme.to_vec(),
            Layout::Dock => theme.iter().filter(|s| s.kind == Kind::Dock).cloned().collect(),
            Layout::Single => single(),
            Layout::Windows => return vec![],
        };
        if layout == Layout::Single {
            for s in &mut l {
                if self.bar_top {
                    s.edge = Edge::Top;
                }
                if self.bar_center && !self.items.keys().any(|k| k.starts_with("single/")) {
                    let (programs, rest): (Vec<Item>, Vec<Item>) = std::mem::take(&mut s.start).into_iter().partition(|i| NEEDED.contains(&i.what.as_str()));
                    (s.center, s.start) = (programs, rest);
                    s.start.retain(|i| i.what != "separator");
                    let n = s.end.iter().position(|i| i.what == "profiles");
                    s.start.extend(n.map(|n| s.end.remove(n)));
                    // nothing before the line any more
                    while s.end.first().is_some_and(|i| i.what == "separator") {
                        s.end.remove(0);
                    }
                }
            }
        }
        for s in &mut l {
            self.ordered(s);
            for items in [&mut s.start, &mut s.center, &mut s.end, &mut s.items] {
                items.retain(|i| !self.hide.contains(&i.what) || !HIDES.contains(&i.what.as_str()));
            }
            if s.kind == Kind::Dock {
                let k = within(self.dock_size, &DOCK);
                s.icon = (s.icon * k).round().clamp(16.0, 96.0);
                s.magnify.to = self.dock_grow.map_or(s.magnify.to, |g| within(g, &GROW));
                light(&mut s.fill, self.dock_fill);
                if let Some(e) = self.dock_side.filter(|e| *e != Edge::Top) {
                    s.edge = e;
                }
                if self.dock_all {
                    s.monitors = On::All;
                }
            } else {
                let k = within(self.bar_size, &BAR);
                (s.size, s.icon) = ((s.size * k).round().clamp(20.0, 96.0), (s.icon * k).round().clamp(16.0, 96.0));
                light(&mut s.fill, self.bar_fill);
                if self.bar_main {
                    s.monitors = On::Primary;
                }
            }
        }
        l
    }
}

impl Custom {
    /// The order of the person. What the file does not say stays where the theme has it, and nothing is there twice.
    fn ordered(&self, s: &mut Surface) {
        let groups = if s.kind == Kind::Dock { &["items"][..] } else { &["start", "center", "end"][..] };
        if !groups.iter().any(|g| self.items.contains_key(&format!("{}/{g}", s.id))) {
            return;
        }
        let mut seen: Vec<String> = vec![];
        let mut made: Vec<Vec<Item>> = groups.iter().map(|g| {
            let l = self.items.get(&format!("{}/{g}", s.id)).map_or(&[][..], Vec::as_slice);
            l.iter().filter(|n| {
                let line = *n == "separator";
                let ok = crate::shell::ITEMS.contains(&n.as_str()) && (line || !seen.contains(n));
                if ok && !line {
                    seen.push((*n).clone());
                }
                ok
            }).take(24).map(|n| Item { what: n.clone() }).collect()
        }).collect();
        for (n, was) in s.groups().into_iter().enumerate() {
            made[n].extend(was.iter().filter(|i| i.what != "separator" && !seen.contains(&i.what)).cloned());
        }
        for (to, l) in s.groups_mut().into_iter().zip(made) {
            *to = l;
        }
    }
    /// Writes down the whole order of a surface, as it is in `s`.
    pub fn order(&mut self, s: &Surface) {
        let groups = if s.kind == Kind::Dock { &["items"][..] } else { &["start", "center", "end"][..] };
        for (g, l) in groups.iter().zip(s.groups()) {
            self.items.insert(format!("{}/{g}", s.id), l.iter().map(|i| i.what.clone()).collect());
        }
    }
    /// A surface goes back to the order of the theme.
    pub fn unorder(&mut self, id: &str) {
        self.items.retain(|k, _| k.split('/').next() != Some(id));
    }
}

/// A whole desktop in one click: which bars there are and how they are. The colour, the picture and the widgets stay as chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Set {
    Eclipse,
    Mac,
    Gnome,
    Kde,
    Eleven,
    Bare,
    Theirs,
}
pub const SETS: [Set; 7] = [Set::Eclipse, Set::Mac, Set::Gnome, Set::Kde, Set::Eleven, Set::Bare, Set::Theirs];
impl Set {
    pub fn wear(self, c: &mut Config) {
        let was = std::mem::take(&mut c.custom);
        // only what is of the bars is of the set
        c.custom = Custom { ring: was.ring, place: was.place, lines: was.lines, clock: was.clock, half_day: was.half_day, widgets: was.widgets, widget_size: was.widget_size, widget_fill: was.widget_fill, games: was.games, sections: was.sections, start_size: was.start_size, ..Default::default() };
        (c.bars, c.dock_hides) = (Layout::Theme, false);
        let hide = |l: &[&str]| l.iter().map(|x| (*x).to_string()).collect();
        let u = &mut c.custom;
        match self {
            Self::Eclipse => {}
            Self::Mac => {
                (u.bar_fill, u.bar_size, u.dock_fill) = (Some(0.35), 0.9, Some(0.55));
                (u.dock_grow, u.dock_size) = (Some(1.7), 1.1);
            }
            Self::Gnome => {
                (u.bar_fill, u.bar_size, u.dock_fill, u.dock_grow) = (Some(1.0), 0.95, Some(0.95), Some(1.0));
                u.hide = hide(&["media-mini", "recycle-bin"]);
                c.dock_hides = true;
            }
            Self::Kde => {
                c.bars = Layout::Single;
                (u.bar_fill, u.bar_size) = (Some(0.92), 0.95);
            }
            Self::Eleven => {
                c.bars = Layout::Single;
                (u.bar_center, u.bar_fill) = (true, Some(0.85));
            }
            Self::Bare => {
                c.bars = Layout::Dock;
                (u.dock_size, u.dock_fill) = (0.85, Some(0.5));
                c.dock_hides = true;
            }
            Self::Theirs => c.bars = Layout::Windows,
        }
    }
    /// The one that is on, when the person changed nothing after it.
    pub fn of(c: &Config) -> Option<Self> {
        SETS.into_iter().find(|s| {
            let mut x = c.clone();
            s.wear(&mut x);
            // with the bar of Windows there is nothing of ours to compare
            x == *c || *s == Self::Theirs && c.bars == Layout::Windows
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn theme() -> Theme {
        Theme::read(include_str!("../../themes/pokeralho.eclipse/darkhub-theme.json")).unwrap()
    }
    fn names(l: &[Item]) -> Vec<&str> {
        l.iter().map(|i| i.what.as_str()).collect()
    }
    #[test]
    fn nothing_chosen_is_the_theme() {
        let (t, mut mine) = (theme(), theme());
        let c = Custom::default();
        c.theme(&mut mine);
        assert_eq!((mine.wallpaper.place.radius, mine.wallpaper.live.reach, &mine.profiles), (t.wallpaper.place.radius, t.wallpaper.live.reach, &t.profiles));
        assert_eq!(c.surfaces(Layout::Theme, &t.surfaces), t.surfaces);
        assert_eq!(c.surfaces(Layout::Single, &t.surfaces), single());
        assert!(c.drawing().is_empty() && c.surfaces(Layout::Windows, &t.surfaces).is_empty());
        // a file of before has none of this
        assert_eq!(serde_json::from_str::<Config>(r#"{"on":true}"#).unwrap().custom, c);
    }
    #[test]
    fn a_widget_is_never_over_the_ring() {
        let ring = [300.0, 400.0, 700.0, 800.0];
        assert_eq!(past(ring, [28.0, 60.0, 348.0, 210.0]), 60.0);
        assert_eq!(past(ring, [28.0, 500.0, 290.0, 650.0]), 500.0);
        assert!(past(ring, [28.0, 300.0, 348.0, 450.0]) > 800.0);
    }
    #[test]
    fn a_file_written_by_hand_breaks_nothing() {
        let mut t = theme();
        let c: Custom = serde_json::from_str(r#"{"ring":99,"place":[-4,7],"lines":-1,"barSize":0,"barFill":9,"dockSize":50,"dockGrow":9,"hide":["launcher","clock","x"],"widgets":{"code":{"player":"left","gpu":"bottom","repos":"up","x":"left"}}}"#).unwrap();
        c.theme(&mut t);
        assert!(t.wallpaper.place.radius <= 0.3 && t.wallpaper.live.reach <= 2.0 && t.wallpaper.place.portrait == [0.1, 0.9] && t.wallpaper.live.lines == 0.0);
        let code: Vec<(&str, &str)> = t.profiles[0].widgets.iter().map(|w| (w.name(), w.at.as_str())).collect();
        assert_eq!(code, [("gpu", "left"), ("player", "bottom")]);
        let l = c.surfaces(Layout::Theme, &t.surfaces);
        let mut wrong = vec![];
        crate::shell::check(&l, &t.profiles, &t.tokens.color, |ok, w| if !ok { wrong.push(w) });
        assert!(wrong.is_empty(), "{wrong:?}");
        assert!(l[1].items.iter().any(|i| i.what == "launcher") && !l[0].end.iter().any(|i| i.what == "clock"));
    }
    #[test]
    fn a_widget_changes_its_side_and_the_others_stay() {
        let t = theme();
        let mut c = Custom::default();
        assert_eq!((c.side(&t, "code", "repos").as_str(), c.side(&t, "code", "gpu").as_str(), c.side(&t, "code", "player").as_str()), ("left", "", "bottom"));
        c.put(&t, "code", "repos", "right");
        c.put(&t, "code", "ports", "");
        let mut mine = t.clone();
        c.theme(&mut mine);
        let l: Vec<(&str, &str)> = mine.profiles[0].widgets.iter().map(|w| (w.name(), w.at.as_str())).collect();
        assert_eq!(l, [("repos", "right"), ("machine", "right"), ("clips-text", "right"), ("player", "bottom")]);
        // what the theme said of them is still there
        assert!(mine.profiles[0].widgets[3].flag("lyrics") && mine.profiles[0].widgets[0].number("show", 9) == 3);
        assert_eq!(mine.profiles[1], t.profiles[1]);
        // of 1.2.0, when the page called it by another name
        c.widgets.insert("focus".into(), [("gpu".to_string(), "right".to_string())].into());
        assert_eq!(c.side(&t, "calm", "gpu"), "right");
        c.put(&t, "calm", "player", "bottom");
        c.theme(&mut mine);
        assert_eq!(mine.profiles[2].widgets.iter().map(Widget::name).collect::<Vec<_>>(), ["gpu", "player"]);
        assert!(!c.widgets.contains_key("focus"));
    }
    #[test]
    fn what_was_chosen_by_sides_becomes_sections() {
        let t = theme();
        let mut c = Custom::default();
        c.put(&t, "code", "repos", "right");
        c.put(&t, "code", "ports", "");
        let (mut before, mut after) = (t.clone(), t.clone());
        c.theme(&mut before);
        let n = c.own(&t).len();
        assert!(n == t.profiles.len() && c.widgets.is_empty());
        c.theme(&mut after);
        assert_eq!(before.profiles, after.profiles);
        // and nothing chosen is the theme, with everything in it
        let mut c = Custom::default();
        c.own(&t);
        let mut after = t.clone();
        c.theme(&mut after);
        assert_eq!(after.profiles, t.profiles);
    }
    #[test]
    fn the_order_of_the_person_keeps_the_menu_and_the_programs() {
        let t = theme();
        let mut c = Custom { dock_side: Some(Edge::Left), ..Default::default() };
        c.items.insert("dock/items".into(), ["recycle-bin", "running", "x", "running"].map(String::from).into());
        c.items.insert("top/end".into(), ["clock", "mark"].map(String::from).into());
        let l = c.surfaces(Layout::Theme, &t.surfaces);
        assert_eq!(names(&l[1].items), ["recycle-bin", "running", "launcher", "pinned"]);
        assert_eq!(l[1].edge, Edge::Left);
        assert_eq!((names(&l[0].start), names(&l[0].end)[..3].to_vec()), (vec!["active-app"], vec!["clock", "mark", "tray"]));
        // written down and read again it is the same
        let mut again = Custom { dock_side: c.dock_side, ..Default::default() };
        l.iter().for_each(|s| again.order(s));
        assert_eq!(again.surfaces(Layout::Theme, &t.surfaces), l);
        again.unorder("dock");
        again.unorder("top");
        again.dock_side = Some(Edge::Top);
        assert_eq!(again.surfaces(Layout::Theme, &t.surfaces), t.surfaces);
    }
    #[test]
    fn each_widget_of_games_may_have_its_own() {
        let mut c = Custom { games: Games { size: Size::Small, count: Some(8), ..Default::default() }, ..Default::default() };
        let mut w = Widget::plain("library");
        assert_eq!((c.games_of(&w).size, c.games_of(&w).count), (Size::Small, Some(8)));
        w.props.extend([("size".to_string(), "large".into()), ("count".to_string(), 99.into()), ("only".to_string(), true.into())]);
        let g = c.games_of(&w);
        assert_eq!((g.size, g.count, g.only), (Size::Large, Some(12), true));
        c.sections = vec![Section { widgets: vec![w], ..Default::default() }];
        c.games_alike();
        assert!(c.sections[0].widgets[0].props.is_empty());
    }
    #[test]
    fn each_set_is_known_after_it_is_chosen() {
        let t = theme();
        let mut c = Config::default();
        assert_eq!(Set::of(&c), Some(Set::Eclipse));
        c.custom.ring = 1.2;
        for s in SETS {
            s.wear(&mut c);
            assert_eq!(Set::of(&c), Some(s));
            assert_eq!(c.custom.ring, 1.2);
            let l = c.custom.surfaces(c.bars, &t.surfaces);
            // somewhere there is the button of the menu and the programs
            assert!(s == Set::Theirs || l.iter().any(|s| [&s.start, &s.center, &s.items].iter().any(|i| ["launcher", "pinned", "running"].iter().all(|n| names(i).contains(n)))), "{s:?}");
        }
        Set::Eleven.wear(&mut c);
        let l = c.custom.surfaces(c.bars, &t.surfaces);
        assert_eq!((names(&l[0].start), names(&l[0].center)), (vec!["profiles"], vec!["launcher", "pinned", "running"]));
        c.custom.bar_size = 1.4;
        assert_eq!(Set::of(&c), None);
    }
}
