//! The page of the desktop (docs/plans/desk-rust.md). It only writes what the person chose and shows what the engine says:
//! everything that touches the desktop is in `DarkHubDesk.exe`, which has no rights of administrator.
mod engine;
mod mine;
mod page;
mod pictures;

pub fn pages() -> Vec<(&'static str, Box<dyn dh_core::Page>)> {
    vec![("desk", Box::new(page::Page::default()))]
}
pub use desk_model::files::{ORDER, Play};
/// For the menus of the desktop: what works in the background now. Written only when it changes.
pub fn tell(on: &[(&'static str, bool)]) {
    use desk_model::files;
    static LAST: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);
    let on: Vec<String> = on.iter().filter(|s| s.1).map(|s| s.0.to_string()).collect();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    // without the desktop on this PC there is nobody to read it
    if last.as_ref() != Some(&on) && engine::data().is_dir() {
        let _ = files::save(&engine::data().join(files::HUB), &files::Hub { pid: std::process::id(), on: on.clone() });
        *last = Some(on);
    }
}
/// For the uninstaller: ends the engine and leaves the desktop as the person had it.
pub fn give_back() {
    let _ = engine::give_back();
}
