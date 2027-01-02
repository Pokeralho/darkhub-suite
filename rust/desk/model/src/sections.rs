//! The sets of widgets of the person: what is in each, and when it comes by itself.
use crate::place::Place;
use crate::shell::{Profile, Widget};
use crate::theme::Theme;
use serde::{Deserialize, Serialize};

pub const MOST: usize = 12;
pub const WIDGETS_MOST: usize = 24;
/// The drawings that a section may have: the ones the engine knows by name.
pub const ICONS: [&str; 16] = ["Code", "Gamepad2", "Moon", "Music", "Coffee", "Palette", "Film", "Star", "Heart", "Zap", "Rocket", "Flame", "Leaf", "Monitor", "Mic", "Camera"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Section {
    pub id: String,
    /// Empty: the name that the theme gives to this `id`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub icon: String,
    pub widgets: Vec<Widget>,
    /// Any of them brings it. None: only by hand.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<When>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum When {
    /// The file of a program that is open: `code.exe`.
    Program { exe: String },
    /// A monitor that is on, as the engine names it. Empty: any one besides the main one.
    Monitor { id: String },
    /// Minutes since midnight. `to` may be on the next day.
    Hours { from: u16, to: u16 },
}
impl Section {
    pub fn of(p: Profile) -> Self {
        Self { id: p.id, icon: p.icon, widgets: p.widgets, ..Default::default() }
    }
    /// As the theme would have it.
    pub fn profile(&self, t: &Theme) -> Profile {
        let theirs = t.profiles.iter().find(|p| p.id == self.id);
        let name = match theirs.filter(|_| self.name.trim().is_empty()) {
            Some(p) => p.name.clone(),
            None => ["pt-BR", "en-US"].map(|l| (l.to_string(), if self.name.trim().is_empty() { self.id.clone() } else { self.name.clone() })).into(),
        };
        let mut widgets: Vec<Widget> = self.widgets.iter().filter(|w| crate::shell::WIDGETS.contains(&w.name())).take(WIDGETS_MOST).cloned().collect();
        name_all(&mut widgets);
        Profile { id: self.id.clone(), icon: self.icon.clone(), name, widgets }
    }
}
/// A name that none of them has: `gpu`, `gpu-2`, `gpu-3`…
pub fn fresh<'a>(base: &str, taken: impl Fn(&str) -> bool + 'a) -> String {
    (1..).map(|n| if n == 1 { base.to_string() } else { format!("{base}-{n}") }).find(|n| !taken(n)).unwrap_or_default()
}
fn name_all(l: &mut [Widget]) {
    for n in 0..l.len() {
        if l[n].id.is_empty() || l[..n].iter().any(|w| w.id == l[n].id) {
            let id = fresh(l[n].name(), |x| l.iter().any(|w| w.id == x));
            l[n].id = id;
        }
    }
}
/// Every widget has a name of its own in its section.
pub fn name(l: &mut [Widget]) {
    name_all(l);
}

/// What the rules look at.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now<'a> {
    pub minute: u16,
    /// The files of the programs that have a window, in small letters.
    pub programs: &'a [String],
    /// The monitors besides the main one.
    pub monitors: &'a [String],
}
impl When {
    /// A program says more than a monitor, and a monitor more than the hour.
    fn rank(&self) -> u8 {
        match self {
            Self::Program { .. } => 0,
            Self::Monitor { .. } => 1,
            Self::Hours { .. } => 2,
        }
    }
    pub fn holds(&self, n: &Now) -> bool {
        match self {
            Self::Program { exe } => !exe.is_empty() && n.programs.iter().any(|p| *p == exe.to_lowercase()),
            Self::Monitor { id } => n.monitors.iter().any(|m| id.is_empty() || m == id),
            Self::Hours { from, to } if from <= to => (*from..*to).contains(&n.minute),
            Self::Hours { from, to } => n.minute >= *from || n.minute < *to,
        }
    }
}
/// The section that the rules ask for now.
pub fn due<'a>(l: &'a [Section], n: &Now) -> Option<&'a str> {
    l.iter().flat_map(|s| s.when.iter().map(move |w| (s, w))).filter(|(_, w)| w.holds(n)).min_by_key(|(_, w)| w.rank()).map(|(s, _)| s.id.as_str())
}
/// A rule changes the section when it begins to hold, and gives back the one of before when it ends. In between, what the
/// person chooses by hand stays.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Turn {
    pub rule: Option<String>,
    pub before: String,
}
impl Turn {
    /// The section to change to.
    pub fn step(&mut self, due: Option<&str>, now: &str) -> Option<String> {
        if due == self.rule.as_deref() {
            return None;
        }
        let was = std::mem::replace(&mut self.rule, due.map(String::from));
        // the person went somewhere else: that is the one to come back to
        if was.as_deref() != Some(now) {
            self.before = now.into();
        }
        match due {
            Some(d) => (d != now).then(|| d.into()),
            None if was.as_deref() == Some(now) && !self.before.is_empty() && self.before != now => Some(std::mem::take(&mut self.before)),
            None => None,
        }
    }
}

// --------------------------------------------------------------- what the editor and the page do to them
pub fn find<'a>(l: &'a mut [Section], id: &str) -> Option<&'a mut Section> {
    l.iter_mut().find(|s| s.id == id)
}
/// A new one after `after`. `like`: with the widgets of that one. None: there are too many.
pub fn add(l: &mut Vec<Section>, name: &str, like: Option<&str>) -> Option<String> {
    if l.len() >= MOST {
        return None;
    }
    let id = fresh("section", |x| l.iter().any(|s| s.id == x));
    let at = like.and_then(|k| l.iter().position(|s| s.id == k));
    let mut s = at.map_or_else(|| Section { icon: "Star".into(), ..Default::default() }, |n| l[n].clone());
    // two that come at the same time would be only one
    (s.id, s.name, s.when) = (id.clone(), cut(name), vec![]);
    l.insert(at.map_or(l.len(), |n| n + 1), s);
    Some(id)
}
/// The name as it is kept.
pub fn cut(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(24).collect()
}
/// The last one stays. True: it left.
pub fn remove(l: &mut Vec<Section>, id: &str) -> bool {
    let n = l.len();
    if n > 1 {
        l.retain(|s| s.id != id);
    }
    l.len() < n
}
impl Section {
    /// The name of the new widget. None: there are too many.
    pub fn put(&mut self, kind: &str, place: Place) -> Option<String> {
        if self.widgets.len() >= WIDGETS_MOST || !crate::shell::WIDGETS.contains(&kind) {
            return None;
        }
        let id = fresh(kind, |x| self.widgets.iter().any(|w| w.id == x));
        self.widgets.push(Widget { id: id.clone(), place: Some(place), ..Widget::plain(kind) });
        Some(id)
    }
    /// The same again, with its options, in another place.
    pub fn twin(&mut self, id: &str, place: Place) -> Option<String> {
        let mut w = self.widgets.iter().find(|w| w.id == id).filter(|_| self.widgets.len() < WIDGETS_MOST)?.clone();
        (w.id, w.place) = (fresh(w.name(), |x| self.widgets.iter().any(|w| w.id == x)), Some(place));
        let id = w.id.clone();
        self.widgets.push(w);
        Some(id)
    }
    pub fn widget(&mut self, id: &str) -> Option<&mut Widget> {
        self.widgets.iter_mut().find(|w| w.id == id)
    }
    /// Back to the columns at the sides, which find the places by themselves.
    pub fn tidy(&mut self) {
        for w in &mut self.widgets {
            if let Some(p) = w.place.take() && p.monitor.is_empty() {
                use crate::place::Anchor::*;
                let side = match p.anchor {
                    TopRight | Right | BottomRight => "right",
                    _ => "left",
                };
                w.at = if w.name() == "player" { "bottom" } else { side }.into();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(id: &str, when: Vec<When>) -> Section {
        Section { id: id.into(), when, ..Default::default() }
    }
    #[test]
    fn a_section_comes_when_it_should() {
        let l = [s("day", vec![When::Hours { from: 540, to: 1080 }]), s("night", vec![When::Hours { from: 1320, to: 360 }]), s("code", vec![When::Program { exe: "Code.exe".into() }]), s("two", vec![When::Monitor { id: String::new() }])];
        let (code, other) = (["code.exe".to_string()], ["ab12".to_string()]);
        let now = |minute, programs, monitors| due(&l, &Now { minute, programs, monitors });
        assert_eq!((now(600, &[], &[]), now(1400, &[], &[]), now(10, &[], &[]), now(360, &[], &[]), now(1080, &[], &[])), (Some("day"), Some("night"), Some("night"), None, None));
        assert_eq!((now(600, &[], &other[..]), now(600, &code[..], &other[..])), (Some("two"), Some("code")));
    }
    #[test]
    fn what_was_chosen_by_hand_stays() {
        let mut t = Turn::default();
        assert_eq!(t.step(None, "calm"), None);
        assert_eq!(t.step(Some("code"), "calm").as_deref(), Some("code"));
        assert_eq!(t.step(Some("code"), "code"), None);
        assert_eq!(t.step(None, "code").as_deref(), Some("calm"));
        // by hand in between: it does not go back to what was there before
        assert_eq!(t.step(Some("code"), "calm").as_deref(), Some("code"));
        assert_eq!(t.step(Some("code"), "play"), None);
        assert_eq!(t.step(None, "play"), None);
        // from one rule to another and then to none
        assert_eq!(t.step(Some("code"), "play").as_deref(), Some("code"));
        assert_eq!(t.step(Some("night"), "code").as_deref(), Some("night"));
        assert_eq!(t.step(None, "night").as_deref(), Some("play"));
    }
    #[test]
    fn sections_come_and_go() {
        let mut l = vec![Section { widgets: vec![Widget::plain("gpu")], name: "Um".into(), ..s("code", vec![When::Hours { from: 0, to: 1 }]) }];
        let id = add(&mut l, "  Dois\n ", Some("code")).unwrap();
        assert_eq!((l[1].id.as_str(), l[1].name.as_str(), l[1].widgets.len(), l[1].when.len()), (id.as_str(), "Dois", 1, 0));
        assert!(remove(&mut l, "code") && !remove(&mut l, &id) && l.len() == 1);
        while add(&mut l, "x", None).is_some() {}
        assert_eq!(l.len(), MOST);
        let ids: std::collections::HashSet<_> = l.iter().map(|s| &s.id).collect();
        assert_eq!(ids.len(), MOST);
    }
    #[test]
    fn there_may_be_many_of_the_same() {
        let mut x = s("a", vec![]);
        let all: Vec<_> = (0..30).filter_map(|_| x.put("gpu", Place::default())).collect();
        assert_eq!((all.len(), all[0].as_str(), all[1].as_str()), (WIDGETS_MOST, "gpu", "gpu-2"));
        assert!(x.twin("gpu", Place::default()).is_none() && x.put("nothing", Place::default()).is_none());
        x.widgets.truncate(1);
        x.widget("gpu").unwrap().scale = 1.5;
        let two = x.twin("gpu", Place::default()).unwrap();
        assert_eq!(x.widget(&two).unwrap().scale, 1.5);
        // a file that was copied by hand has the same name twice
        x.widgets[1].id = "gpu".into();
        let p = x.profile(&Theme::default());
        assert!(p.widgets[0].id != p.widgets[1].id);
    }
}
