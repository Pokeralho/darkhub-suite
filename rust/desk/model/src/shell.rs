//! What a theme puts on the desktop besides the picture: bars, a dock and widgets by profile. And the pure rules of them.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What may stand on a bar or on a dock.
pub const ITEMS: [&str; 15] = ["launcher", "mark", "active-app", "profiles", "tray", "media-mini", "network", "volume", "battery", "clock", "notifications", "pinned", "running", "separator", "recycle-bin"];
pub const WIDGETS: [&str; 9] = ["clock", "repos", "ports", "machine", "clips-text", "library", "last-session", "gpu", "player"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Bar,
    Dock,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Top,
    Bottom,
    /// Only a dock stands at the sides.
    Left,
    Right,
}
impl Edge {
    /// The programs are one under the other.
    pub fn side(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum On {
    #[default]
    All,
    Primary,
}
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Item {
    #[serde(rename = "use")]
    pub what: String,
}
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Surface {
    pub id: String,
    pub kind: Kind,
    pub edge: Edge,
    pub size: f32,
    pub monitors: On,
    /// `colour/opacity`.
    pub fill: String,
    /// How far a dock floats from the edge, how large its icons are and how much they grow.
    pub float: f32,
    pub icon: f32,
    pub magnify: Magnify,
    pub start: Vec<Item>,
    pub center: Vec<Item>,
    pub end: Vec<Item>,
    pub items: Vec<Item>,
}
impl Default for Surface {
    fn default() -> Self {
        Self { id: String::new(), kind: Kind::Bar, edge: Edge::Top, size: 32.0, monitors: On::All, fill: "ground/0.72".into(), float: 10.0, icon: 48.0, magnify: Magnify::default(), start: vec![], center: vec![], end: vec![], items: vec![] }
    }
}
impl Surface {
    /// The items of a dock, or the three groups of a bar.
    pub fn groups(&self) -> Vec<&Vec<Item>> {
        if self.kind == Kind::Dock { vec![&self.items] } else { vec![&self.start, &self.center, &self.end] }
    }
    pub fn groups_mut(&mut self) -> Vec<&mut Vec<Item>> {
        if self.kind == Kind::Dock { vec![&mut self.items] } else { vec![&mut self.start, &mut self.center, &mut self.end] }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Magnify {
    pub to: f32,
    pub reach: f32,
}
impl Default for Magnify {
    fn default() -> Self {
        Self { to: 1.0, reach: 2.5 }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub icon: String,
    pub name: BTreeMap<String, String>,
    pub widgets: Vec<Widget>,
}
/// How large one widget may be beside the others, and how wide.
pub const ZOOM: std::ops::RangeInclusive<f32> = 0.6..=2.0;
pub const WIDE: std::ops::RangeInclusive<f32> = 180.0..=900.0;

/// Of a theme, and of the person in `custom.sections`: the same one, written in the same way.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widget {
    /// Its name in its section: there may be more than one of the same kind.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(rename = "use", skip_serializing_if = "String::is_empty")]
    pub what: String,
    /// A file of the theme, in place of one of ours.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub script: String,
    /// `left`, `right` or `bottom`, one below the other in the order of the file. It counts while there is no `place`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub at: String,
    /// Where the person put it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<crate::place::Place>,
    pub size: [f32; 2],
    /// In times of the size of all of them; 0 is the same as 1.
    #[serde(skip_serializing_if = "is_zero")]
    pub scale: f32,
    /// What `options::of` says that may be chosen.
    pub props: serde_json::Map<String, serde_json::Value>,
}
fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
impl Widget {
    /// One that the theme does not have in this profile, with nothing asked of it.
    pub fn plain(name: &str) -> Self {
        let mut props = serde_json::Map::new();
        if name == "player" {
            props.extend([("visualizer".to_string(), true.into()), ("bars".to_string(), 48.into())]);
        }
        Self { id: name.into(), what: name.into(), size: [if name == "player" { 460.0 } else { 320.0 }, 0.0], props, ..Default::default() }
    }
    /// The player of a theme is a file of it.
    pub fn name(&self) -> &str {
        if self.script.rsplit('/').next() == Some("player.luau") { "player" } else { &self.what }
    }
    pub fn zoom(&self) -> f32 {
        if self.scale.is_finite() && self.scale > 0.0 { self.scale.clamp(*ZOOM.start(), *ZOOM.end()) } else { 1.0 }
    }
    pub fn wide(&self) -> f32 {
        if self.size[0].is_finite() && self.size[0] > 0.0 { self.size[0].clamp(*WIDE.start(), *WIDE.end()) } else { 320.0 }
    }
    pub fn number(&self, name: &str, or: usize) -> usize {
        self.props.get(name).and_then(|v| v.as_u64()).map_or(or, |n| n.min(200) as usize)
    }
    pub fn flag(&self, name: &str) -> bool {
        self.props.get(name).and_then(|v| v.as_bool()).unwrap_or(false)
    }
}

/// Which bars there are, chosen on the page over what the theme brings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layout {
    /// As the theme draws it.
    #[default]
    Theme,
    /// One bar at the bottom, with the programs on it.
    Single,
    /// Only the dock of the theme.
    Dock,
    /// The bar of Windows stays.
    Windows,
}
pub fn single() -> Vec<Surface> {
    let l = |names: &[&str]| names.iter().map(|n| Item { what: (*n).into() }).collect();
    vec![Surface { id: "single".into(), edge: Edge::Bottom, size: 48.0, icon: 34.0, start: l(&["launcher", "separator", "pinned", "running"]), center: vec![], end: l(&["profiles", "separator", "tray", "network", "volume", "battery", "clock", "notifications"]), ..Default::default() }]
}

/// `panel/0.82`: the name of a colour and how much of it.
pub fn fill(s: &str) -> Option<(&str, f32)> {
    let (name, a) = s.split_once('/').unwrap_or((s, "1"));
    a.parse::<f32>().ok().filter(|a| (0.0..=1.0).contains(a)).map(|a| (name, a))
}
/// How much the icon at `at` grows when the mouse is at `mouse`, both in icons.
pub fn grow(at: f32, mouse: f32, m: Magnify) -> f32 {
    let d = ((at - mouse).abs() / m.reach.max(0.1)).min(1.0);
    1.0 + (m.to - 1.0) * (0.5 + 0.5 * (d * std::f32::consts::PI).cos())
}

pub fn check(surfaces: &[Surface], profiles: &[Profile], colours: &BTreeMap<String, String>, mut ask: impl FnMut(bool, String)) {
    ask(surfaces.len() <= 4, "surfaces: more than 4".into());
    for s in surfaces {
        let id = &s.id;
        ask(fill(&s.fill).is_some_and(|(n, _)| colours.contains_key(n)), format!("surfaces.{id}.fill: {:?} is not colour/opacity", s.fill));
        ask((20.0..=96.0).contains(&s.size) && (16.0..=96.0).contains(&s.icon) && (0.0..=64.0).contains(&s.float), format!("surfaces.{id}: size is from 20 to 96, icon from 16 to 96, float up to 64"));
        ask((1.0..=2.0).contains(&s.magnify.to) && (0.5..=8.0).contains(&s.magnify.reach), format!("surfaces.{id}.magnify: to is from 1 to 2, reach from 0.5 to 8"));
        ask(if s.kind == Kind::Bar { !s.edge.side() } else { s.edge != Edge::Top }, format!("surfaces.{id}.edge: a dock does not stand at the top, and a bar not at the sides"));
        for i in s.start.iter().chain(&s.center).chain(&s.end).chain(&s.items) {
            ask(ITEMS.contains(&i.what.as_str()), format!("surfaces.{id}: {:?} does not exist", i.what));
        }
    }
    ask(profiles.len() <= 6, "profiles: more than 6".into());
    for p in profiles {
        ask(p.widgets.len() <= 12, format!("profiles.{}: more than 12 widgets", p.id));
        for w in &p.widgets {
            ask(if w.script.is_empty() { WIDGETS.contains(&w.what.as_str()) } else { crate::theme::inside(&w.script) && w.script.ends_with(".luau") }, format!("profiles.{}: {:?} does not exist", p.id, if w.script.is_empty() { &w.what } else { &w.script }));
            ask(w.size.iter().all(|x| (0.0..=1200.0).contains(x)), format!("profiles.{}.size: up to 1200", p.id));
        }
    }
}

/// Small letters without accents, as people type when they look for something.
pub fn plain(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).map(|c| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        c => c,
    }).collect()
}
/// How well a name answers what was typed, both of them `plain`. 0: not at all.
pub fn score(name: &str, typed: &str) -> u32 {
    let words = || name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let short = 20u32.saturating_sub(name.chars().count() as u32 / 2); // of two equals, the one with less besides it
    if typed.is_empty() {
        return 0;
    }
    if name == typed {
        return 500;
    }
    short + if name.starts_with(typed) {
        400
    } else if words().any(|w| w.starts_with(typed)) {
        300
    } else if typed.chars().count() > 1 && words().filter_map(|w| w.chars().next()).collect::<String>().starts_with(typed) {
        260
    } else if typed.contains(' ') && typed.split_whitespace().all(|t| words().any(|w| w.starts_with(t))) {
        240
    } else if typed.chars().count() > 2 && name.contains(typed) {
        140
    } else {
        return 0;
    }
}

/// `[mm:ss.xx] words`, sorted: seconds and the line.
pub fn lyrics(text: &str) -> Vec<(f32, String)> {
    let mut all = vec![];
    for line in text.lines() {
        let (mut rest, mut at) = (line.trim(), vec![]);
        while let Some((stamp, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(t) = stamp.split_once(':').and_then(|(m, s)| Some(m.parse::<u32>().ok()? as f32 * 60.0 + s.parse::<f32>().ok().filter(|s| s.is_finite())?)) else { break };
            at.push(t);
            rest = after.trim();
        }
        all.extend(at.into_iter().map(|t| (t, rest.chars().take(200).collect())));
    }
    all.sort_by(|a: &(f32, String), b| a.0.total_cmp(&b.0));
    all
}
/// The line being sung, and the next one.
pub fn sung(l: &[(f32, String)], at: f32) -> (&str, &str) {
    let n = l.partition_point(|x| x.0 <= at);
    let text = |i: usize| l.get(i).map_or("", |x| x.1.as_str());
    (n.checked_sub(1).map_or("", text), text(n))
}
/// How loud each of `n` bands is, from low to high, 0..1. `samples`: a power of two of them.
pub fn bands(samples: &[f32], rate: f32, n: usize) -> Vec<f32> {
    let len = samples.len();
    if !len.is_power_of_two() || len < 64 || n == 0 {
        return vec![0.0; n];
    }
    let bits = len.trailing_zeros();
    let mut v: Vec<(f32, f32)> = (0..len).map(|i| {
        let j = (i as u32).reverse_bits() as usize >> (32 - bits);
        // fades at both ends, or the cut would sound like every band
        (samples[j] * (0.5 - 0.5 * (std::f32::consts::TAU * j as f32 / len as f32).cos()), 0.0)
    }).collect();
    let mut size = 2;
    while size <= len {
        let (ws, wc) = (-std::f32::consts::TAU / size as f32).sin_cos();
        for part in v.chunks_exact_mut(size) {
            let (mut c, mut s) = (1.0, 0.0);
            let (a, b) = part.split_at_mut(size / 2);
            for (a, b) in a.iter_mut().zip(b) {
                let t = (b.0 * c - b.1 * s, b.0 * s + b.1 * c);
                *b = (a.0 - t.0, a.1 - t.1);
                *a = (a.0 + t.0, a.1 + t.1);
                (c, s) = (c * wc - s * ws, c * ws + s * wc);
            }
        }
        size *= 2;
    }
    let bin = |hz: f32| (hz * len as f32 / rate).round() as usize;
    let edge = |i: usize| 45.0 * (14_000.0f32 / 45.0).powf(i as f32 / n as f32);
    let mut last = 1;
    (0..n).map(|i| {
        // each band has at least one line of its own, also where they are narrower than one
        let from = bin(edge(i)).max(last).min(len / 2 - 1);
        let to = bin(edge(i + 1)).max(from + 1).min(len / 2);
        last = to;
        let peak = v[from..to].iter().map(|x| x.0.hypot(x.1)).fold(0.0, f32::max) / (len as f32 / 4.0);
        let db = 20.0 * peak.max(1e-6).log10() + 10.0 * (i as f32 / n as f32); // high notes carry less
        ((db + 62.0) / 58.0).clamp(0.0, 1.0)
    }).collect()
}

/// Music played low moves the lines as much as music played loud: who listens at 5% of the volume sees the same drawing.
/// It follows how loud the last seconds were, so a quiet part of a song is still quieter than its chorus.
#[derive(Default)]
pub struct Gain(f32);
impl Gain {
    const FULL: f32 = 0.6;
    const MOST: f32 = 60.0;
    /// `peak`: the loudest of what was just heard, 0..1; `dt`: seconds since the last time.
    pub fn see(&mut self, peak: f32, dt: f32) -> f32 {
        self.0 = if peak > self.0 { self.0 + (peak - self.0) * (dt * 25.0).min(1.0) } else { self.0 * (-dt / 6.0).exp() };
        (Self::FULL / self.0.max(1e-6)).clamp(1.0, Self::MOST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn low_music_moves_as_much_as_loud_one() {
        let top = |loud: f32| {
            let mut g = Gain::default();
            let k = (0..60).map(|_| g.see(loud, 0.016)).last().unwrap();
            let s: Vec<f32> = (0..2048).map(|i| (std::f32::consts::TAU * 200.0 * i as f32 / 48000.0).sin() * loud * k).collect();
            bands(&s, 48000.0, 48).into_iter().fold(0.0, f32::max)
        };
        assert!((top(0.018) - top(0.6)).abs() < 0.02 && top(0.018) > 0.8, "{} {}", top(0.018), top(0.6));
        // a loud one is not made louder, a pause is not made into noise at once, and a click leaves in seconds
        let mut g = Gain::default();
        assert_eq!((0..60).map(|_| g.see(1.0, 0.016)).last().unwrap(), 1.0);
        assert!(g.see(0.0, 0.016) == 1.0 && (0..2000).map(|_| g.see(0.02, 0.016)).last().unwrap() > 20.0);
    }
    #[test]
    fn a_tone_moves_its_own_bar() {
        let tone = |hz: f32| (0..2048).map(|i| (std::f32::consts::TAU * hz * i as f32 / 48000.0).sin() * 0.5).collect::<Vec<_>>();
        let top = |v: Vec<f32>| v.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
        let (low, mid, high) = (top(bands(&tone(80.0), 48000.0, 48)), top(bands(&tone(1000.0), 48000.0, 48)), top(bands(&tone(9000.0), 48000.0, 48)));
        assert!(low < mid && mid < high && high < 48, "{low} {mid} {high}");
        assert!(bands(&[0.0; 2048], 48000.0, 48).iter().all(|x| *x == 0.0) && bands(&[1.0; 7], 48000.0, 3) == [0.0; 3]);
    }
    #[test]
    fn a_name_is_found_as_people_type() {
        assert_eq!(plain("Edição ÀÉ"), "edicao ae");
        let s = |q: &str| score("visual studio code", q);
        assert!(s("visual") > s("studio") && s("studio") > s("vsc") && s("vsc") > s("code vis") && s("code vis") > s("isual") && s("isual") > 0);
        assert!(s("x") == 0 && s("") == 0 && s("tu") == 0 && score("paint", "paint") > score("paint 3d", "paint"));
    }
    #[test]
    fn words_follow_the_music() {
        let l = lyrics("[ar: x]\n[00:10.50] one\n[00:20.00][00:05.00]two\nnothing\n[xx:yy]bad\n[00:nan]bad");
        assert_eq!(l, [(5.0, "two".into()), (10.5, "one".into()), (20.0, "two".to_string())]);
        assert_eq!((sung(&l, 0.0), sung(&l, 12.0), sung(&l, 99.0)), (("", "two"), ("one", "two"), ("two", "")));
    }
    #[test]
    fn the_icon_under_the_mouse_grows_most() {
        let m = Magnify { to: 1.4, reach: 2.5 };
        assert!((grow(3.0, 3.0, m) - 1.4).abs() < 1e-5 && grow(4.0, 3.0, m) > grow(5.0, 3.0, m) && (grow(9.0, 3.0, m) - 1.0).abs() < 1e-5);
        assert_eq!((fill("panel/0.82"), fill("a/2"), fill("a")), (Some(("panel", 0.82)), None, Some(("a", 1.0))));
    }
}
