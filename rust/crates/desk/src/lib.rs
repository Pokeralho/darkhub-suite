//! The page of the desktop (docs/plans/desk-rust.md). It only writes what the person chose and shows what the engine says:
//! everything that touches the desktop is in `DarkHubDesk.exe`, which has no rights of administrator.
mod engine;
mod keys;
mod mine;
mod page;
mod pictures;

pub fn pages() -> Vec<(&'static str, Box<dyn dh_core::Page>)> {
    vec![("desk", Box::new(page::Page::default()))]
}
pub use desk_model::files::{ORDER, Play};
/// For the menus of the desktop: what works in the background now. Written only when it changes, and never here: the window calls
/// this in every frame, and a file goes to the disk before the call comes back.
pub fn tell(on: &[(&'static str, bool)]) {
    use desk_model::files;
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};
    struct Told {
        on: Option<Vec<&'static str>>,
        /// On the disk. Without the desktop on this PC there is nobody to read it: looked at again a little later.
        done: bool,
        at: Option<Instant>,
        busy: bool,
    }
    static LAST: Mutex<Told> = Mutex::new(Told { on: None, done: false, at: None, busy: false });
    let last = || LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let now = on.iter().filter(|s| s.1).map(|s| s.0);
    let mut l = last();
    if !l.on.as_ref().is_some_and(|w| w.iter().copied().eq(now.clone())) {
        (l.on, l.done, l.at) = (Some(now.collect()), false, None);
    }
    if l.done || l.busy || l.at.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
        return;
    }
    (l.busy, l.at) = (true, Some(Instant::now()));
    std::thread::spawn(move || {
        let said = last().on.clone().unwrap_or_default();
        let hub = files::Hub { pid: std::process::id(), on: said.iter().map(ToString::to_string).collect() };
        let ok = engine::data().is_dir() && files::save(&engine::data().join(files::HUB), &hub).is_ok();
        let mut l = last();
        l.busy = false;
        if l.on.as_ref() == Some(&said) {
            l.done = ok;
        }
    });
}
/// For the uninstaller: ends the engine and leaves the desktop as the person had it.
pub fn give_back() {
    let _ = engine::give_back();
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_model::files;
    use std::time::{Duration, Instant};
    #[test]
    fn the_menus_are_told_without_the_window_waiting() {
        let _one = engine::fake::clean();
        let f = engine::data().join(files::HUB);
        let read = || files::load::<files::Hub>(&f).map(|h| h.on);
        // nobody has a desktop here: nothing is written
        tell(&[("clips", true)]);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(read(), None);
        std::fs::create_dir_all(engine::data()).unwrap();
        let mut slow = vec![];
        for n in 0..400 {
            let t = Instant::now();
            tell(&[("clips", n % 2 == 0), ("overlay", n == 399)]);
            slow.extend(Some(t.elapsed()).filter(|t| *t > Duration::from_millis(25)));
            std::thread::sleep(Duration::from_millis(1));
        }
        let until = Instant::now() + Duration::from_secs(5);
        while read() != Some(vec!["overlay".to_string()]) && Instant::now() < until {
            tell(&[("clips", false), ("overlay", true)]);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(read(), Some(vec!["overlay".to_string()]));
        // Windows itself stops a program for longer now and then
        assert!(slow.len() < 5, "{slow:?}");
    }
}
