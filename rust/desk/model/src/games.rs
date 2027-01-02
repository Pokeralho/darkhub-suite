//! The games of the library on the desktop: the pictures that DarkHub found for them, and which ones the person wants to see.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// In the data folder of DarkHub, beside `library.json`. Only DarkHub writes it; the desktop only reads it.
pub const PICTURES: &str = "game-pictures.json";

/// By the id of the game in the library.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pictures {
    pub games: BTreeMap<String, Picture>,
}
/// Files of this PC. Empty: there is none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Picture {
    /// Tall art, as of the store.
    pub cover: String,
    /// A picture, an `.ico`, or the program whose icon it is: for a game without a cover.
    pub icon: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Size {
    Small,
    #[default]
    Medium,
    Large,
}
/// How many games the widget may show.
pub const COUNT: std::ops::RangeInclusive<usize> = 1..=12;

/// The widget of games as the person wants it. Games are written by their id in the library; one that left it is skipped.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Games {
    pub size: Size,
    /// None: as many as the theme says.
    pub count: Option<usize>,
    /// Always first, in this order.
    pub pinned: Vec<String>,
    /// Never there.
    pub hidden: Vec<String>,
    /// Only the pinned ones, and not the last played after them.
    pub only: bool,
}
impl Games {
    pub fn many(&self, theme: usize) -> usize {
        self.count.unwrap_or(theme).clamp(*COUNT.start(), *COUNT.end())
    }
    /// What the widget shows, of `all`, which comes with the last played first.
    pub fn pick<'a, T>(&self, all: &'a [T], id: impl Fn(&T) -> &str, theme: usize) -> Vec<&'a T> {
        // a file written by hand may pin the same one twice: it is shown once
        let first = self.pinned.iter().enumerate().filter(|(n, p)| !self.pinned[..*n].contains(p)).filter_map(|(_, p)| all.iter().find(|g| id(g) == p));
        let rest = all.iter().filter(|g| !self.only && !self.pinned.iter().any(|p| p == id(g)));
        first.chain(rest).filter(|g| !self.hidden.iter().any(|h| h == id(g))).take(self.many(theme)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_person_chooses_the_games() {
        let all = ["a", "b", "c", "d", "e"];
        let l = |x: &[&str]| x.iter().map(ToString::to_string).collect::<Vec<_>>();
        let pick = |g: &Games| g.pick(&all, |x| x, 3).into_iter().copied().collect::<Vec<_>>();
        assert_eq!(pick(&Games::default()), ["a", "b", "c"]);
        let mut g = Games { pinned: l(&["d", "gone", "b", "d"]), hidden: l(&["a"]), ..Default::default() };
        assert_eq!(pick(&g), ["d", "b", "c"]);
        g.count = Some(99);
        assert_eq!(pick(&g), ["d", "b", "c", "e"]);
        g.only = true;
        assert_eq!(pick(&g), ["d", "b"]);
        assert_eq!(pick(&Games { count: Some(0), ..Default::default() }), ["a"]);
    }
    #[test]
    fn a_file_of_before_still_reads() {
        assert_eq!(serde_json::from_str::<Games>("{}").unwrap(), Games::default());
        let p: Pictures = serde_json::from_str(r#"{"games":{"g1":{"icon":"C:\\g.exe"}}}"#).unwrap();
        assert_eq!((p.games["g1"].cover.as_str(), p.games["g1"].icon.as_str()), ("", r"C:\g.exe"));
    }
}
