//! What stays from one opening to the next: the last result, the choices of the person and the journal.
use super::Status;
use super::plan::Item;
use serde::{Deserialize, Serialize};

const LAST: &str = "driver-last";
const CHOICES: &str = "driver-choices";
const JOURNAL: &str = "driver-journal";
/// The oldest entries go first.
const ENTRIES: usize = 200;

/// The last search, shown until the new one answers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Last {
    /// Unix ms.
    pub at: i64,
    pub items: Vec<Item>,
}
impl Last {
    pub fn load() -> Self {
        dh_core::settings::load(LAST)
    }
    pub fn save(&self) {
        dh_core::settings::save_later(LAST, self);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub restore: bool,
    /// "source version" of what the person does not want to hear about again.
    pub ignored: Vec<String>,
}
impl Default for Choices {
    fn default() -> Self {
        Self { restore: true, ignored: vec![] }
    }
}
impl Choices {
    pub fn load() -> Self {
        dh_core::settings::load(CHOICES)
    }
    pub fn save(&self) {
        dh_core::settings::save_later(CHOICES, self);
    }
    /// The same package in the next search. A newer version is asked about again.
    pub fn key(i: &Item) -> String {
        format!("{} {}", if i.version.is_empty() { &i.id } else { &i.title }, i.version)
    }
    pub fn ignores(&self, i: &Item) -> bool {
        !i.recommended && self.ignored.contains(&Self::key(i))
    }
}

/// One driver that DarkHub changed, or tried to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix ms.
    pub at: i64,
    pub device: String,
    pub from: String,
    pub to: String,
    pub result: Status,
    pub detail: String,
}
/// The newest first.
pub fn journal() -> Vec<Entry> {
    dh_core::settings::load(JOURNAL)
}
pub fn write(new: Vec<Entry>) {
    if !new.is_empty() {
        let _ = dh_core::settings::save(JOURNAL, &joined(new, journal()));
    }
}
fn joined(new: Vec<Entry>, old: Vec<Entry>) -> Vec<Entry> {
    let mut l: Vec<Entry> = new.into_iter().chain(old).collect();
    l.sort_by_key(|e| std::cmp::Reverse(e.at)); // stable: the ones of one installation keep their order
    l.truncate(ENTRIES);
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::plan::{Source, Vendor};
    fn e(at: i64, to: &str) -> Entry {
        Entry { at, device: "RTX".into(), from: "1".into(), to: to.into(), result: Status::Done, detail: String::new() }
    }
    #[test]
    fn the_journal_keeps_the_newest() {
        let mut l = vec![];
        for n in 0..250 {
            l = joined(vec![e(n, "a"), e(n, "b")], l);
        }
        assert_eq!((l.len(), l[0].at, l[0].to.as_str(), l[1].to.as_str(), l[199].at), (200, 249, "a", "b", 150));
        let s = serde_json::to_string(&l[..1]).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Entry>>(&s).unwrap(), l[..1]);
    }
    #[test]
    fn an_ignored_version_is_only_that_one() {
        let i = |v: &str| Item { id: "maker:x".into(), source: Source::Maker(Vendor::Nvidia), title: "GeForce".into(), version: v.into(), ..Default::default() };
        let c = Choices { ignored: vec![Choices::key(&i("630.1"))], ..Default::default() };
        assert!(c.ignores(&i("630.1")) && !c.ignores(&i("631.0")));
        assert!(!c.ignores(&Item { recommended: true, ..i("630.1") }), "a card without a driver is never hidden");
        let l = Last { at: 7, items: vec![i("630.1")] };
        assert_eq!(serde_json::from_str::<Last>(&serde_json::to_string(&l).unwrap()).unwrap(), l);
        assert_eq!(serde_json::from_str::<Last>("{}").unwrap(), Last::default());
    }
}
