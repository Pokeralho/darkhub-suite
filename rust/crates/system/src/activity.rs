//! What DarkHub did lately, shown on the dashboard.
use dh_core::settings;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone)]
pub struct Entry {
    pub at: i64,
    pub title: String,
    pub detail: String,
}

static LOCK: Mutex<()> = Mutex::new(());

pub fn add(title: &str, detail: &str) {
    let _g = LOCK.lock();
    let mut l: Vec<Entry> = settings::load("activity");
    l.insert(0, Entry { at: crate::now(), title: title.into(), detail: detail.into() });
    l.truncate(20);
    let _ = settings::save("activity", &l); // a lost line of history is not worth an error
}

pub fn list() -> Vec<Entry> {
    settings::load("activity")
}
