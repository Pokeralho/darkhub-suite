//! The engine of DarkHub for Linux. It only reads and writes files (`/etc`, `/proc/sys`, `/sys`, `~/.config`) under a root
//! folder given by the caller, and never runs a program: the same code works on a made-up tree in the tests.
pub mod engine;
pub mod pc;
#[cfg(test)]
mod testing;
pub mod tree;
pub mod tweaks;

use serde::Serialize;

/// A text for the user, in both languages.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Msg {
    pub pt: String,
    pub en: String,
}
pub fn msg(pt: impl Into<String>, en: impl Into<String>) -> Msg {
    Msg { pt: pt.into(), en: en.into() }
}
impl Msg {
    pub fn get(&self, pt: bool) -> &str {
        if pt { &self.pt } else { &self.en }
    }
}
