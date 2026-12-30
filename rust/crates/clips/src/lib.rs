//! Records the screen and keeps its last seconds. The card draws and encodes the pictures (`grab`, `coder`), one ffmpeg makes pieces of a second
//! of them (`capture`), another one joins them with the sound (`joiner`); `engine` decides which pieces go where.
use dh_core::i18n::{I18n, Lang};

mod capture;
mod coder;
mod cut;
mod engine;
mod ff;
mod files;
mod grab;
mod joiner;
mod keys;
mod page;
mod ring;
mod sound;
mod trim;

pub fn pages() -> Vec<(&'static str, Box<dyn dh_core::Page>)> {
    vec![("clips", Box::<page::Page>::default())]
}

/// A message made on another thread, which does not know the language of the screen.
#[derive(Clone, Debug, PartialEq)]
struct Say(String, String);
impl Say {
    fn of(&self, t: &I18n) -> &str {
        if t.lang == Lang::Pt { &self.0 } else { &self.1 }
    }
}
macro_rules! say {
    ($pt:literal, $en:literal $(, $a:expr)* $(,)?) => { $crate::Say(format!($pt $(, $a)*), format!($en $(, $a)*)) };
}
use say;
/// Text that Windows or ffmpeg wrote.
impl From<String> for Say {
    fn from(s: String) -> Self {
        Self(s.clone(), s)
    }
}
impl From<std::io::Error> for Say {
    fn from(e: std::io::Error) -> Self {
        e.to_string().into()
    }
}
type R<T> = Result<T, Say>;

/// The guard of a mutex, also after a thread died holding it.
fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
