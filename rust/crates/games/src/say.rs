//! The line that tells how the last action of a page went.
use crate::fsx::{Fail, Res, fail};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui;
use eframe::egui::{Color32, Ui};

#[derive(Default, Debug)]
pub struct Say(Option<(Color32, String)>);
impl Say {
    pub fn ok(&mut self, s: impl Into<String>) {
        self.0 = Some((P.ok, s.into()));
    }
    pub fn warn(&mut self, s: impl Into<String>) {
        self.0 = Some((P.warn, s.into()));
    }
    pub fn bad(&mut self, t: &I18n, f: &Fail) {
        self.0 = Some((P.bad, f.text(t)));
    }
    pub fn clear(&mut self) {
        self.0 = None;
    }
    pub fn show(&self, ui: &mut Ui) {
        if let Some((c, s)) = &self.0 {
            ui::notice(ui, *c, s);
        }
    }
}

/// Answer of a background job, with a thread that died turned into an error too.
pub fn settle<T>(r: Result<Res<T>, ()>) -> Res<T> {
    r.unwrap_or_else(|()| Err(fail("A tarefa parou por um erro interno.", "The task stopped because of an internal error.")))
}

/// Text of the catalogue with its `{name}` parts filled in.
pub fn fill(s: &str, parts: &[(&str, &str)]) -> String {
    parts.iter().fold(s.to_string(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}
