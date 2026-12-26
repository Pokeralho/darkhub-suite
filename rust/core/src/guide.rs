//! What every tool does, in the words of who uses it: the pages of the guide and the first opening read from here.
use crate::i18n::I18n;

mod games;
mod hardware;
mod home;
mod online;
mod system;
mod tools;

#[derive(Clone, Copy)]
pub struct Text(pub &'static str, pub &'static str);
/// Named like the one of `I18n`: the template of the translations finds the texts by it.
const fn tx(pt: &'static str, en: &'static str) -> Text {
    Text(pt, en)
}
impl Text {
    pub fn of<'a>(&self, t: &'a I18n) -> &'a str {
        t.tx(self.0, self.1)
    }
}

pub struct Tool {
    /// The one of the menu.
    pub id: &'static str,
    /// What it is for and what the person gets from it.
    pub what: Text,
    /// A situation in which it helps.
    pub when: Text,
    /// What it changes in the PC and how that goes back, or that it only reads.
    pub safe: Text,
    pub parts: &'static [Part],
}
/// One thing that can be done there.
pub struct Part {
    pub name: Text,
    pub text: Text,
    /// Where it is inside the page (`open_tab`); empty = the page as it opens.
    pub tab: &'static str,
}
const fn p(name: Text, text: Text, tab: &'static str) -> Part {
    Part { name, text, tab }
}

pub fn all() -> impl Iterator<Item = &'static Tool> {
    [home::TOOLS, games::TOOLS, hardware::TOOLS, system::TOOLS, tools::TOOLS, online::TOOLS].into_iter().flatten()
}
/// Without the settings, which are not a tool of the menu.
pub fn tools() -> impl Iterator<Item = &'static Tool> {
    all().filter(|t| t.id != "settings")
}
pub fn find(id: &str) -> Option<&'static Tool> {
    all().find(|t| t.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_tool_of_the_menu_is_explained() {
        let menu: Vec<_> = crate::nav::SECTIONS.iter().flat_map(|s| s.items).map(|i| i.id).filter(|i| !matches!(*i, "home" | "guide")).collect();
        let mut l: Vec<_> = all().map(|t| t.id).collect();
        assert_eq!(menu.iter().filter(|i| !l.contains(i)).collect::<Vec<_>>(), [&""; 0], "not explained");
        l.retain(|i| !menu.contains(i) && *i != "settings");
        assert!(l.is_empty(), "not in the menu: {l:?}");
        for t in all() {
            assert!((2..=14).contains(&t.parts.len()), "{}", t.id);
            let texts = [t.what, t.when, t.safe].into_iter().chain(t.parts.iter().flat_map(|p| [p.name, p.text]));
            for x in texts.flat_map(|x| [x.0, x.1]) {
                assert!(x.len() > 2 && x.trim() == x && !x.contains(['—', '–']), "{}: {x}", t.id);
            }
            assert!(t.parts.iter().all(|p| p.name.0.chars().count() <= 34 && p.text.0.chars().count() <= 170 && p.text.1.chars().count() <= 170), "{}: a name or a text is too long", t.id);
        }
    }
}
