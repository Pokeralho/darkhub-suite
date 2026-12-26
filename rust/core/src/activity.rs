//! What DarkHub did lately, shown on the dashboard.
use crate::settings;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone)]
pub struct Entry {
    /// Milliseconds since 1970.
    pub at: i64,
    pub title: String,
    pub detail: String,
    /// The tool that did it: its icon is on the line, and a click opens it. Empty in old files.
    #[serde(default)]
    pub page: String,
}

/// Read from the disk once.
static LIST: Mutex<Option<Vec<Entry>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    f(LIST.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| settings::load("activity")))
}

pub fn add(page: &str, title: &str, detail: &str) {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    with(|l| {
        l.insert(0, Entry { at, title: title.into(), detail: detail.into(), page: page.into() });
        l.truncate(20);
        settings::save_later("activity", l);
    });
}

/// Newest first.
pub fn list() -> Vec<Entry> {
    with(|l| l.clone())
}
