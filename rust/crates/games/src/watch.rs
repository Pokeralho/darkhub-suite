//! What is open on the PC, for the pages that say so while they are on the screen. Asked on a thread of its own, and the
//! window is only painted again when the answer is another one: beside a game, every painting costs the game a frame.
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(3);

struct Shared<T> {
    new: Mutex<Option<T>>,
    again: AtomicBool,
}
/// Dropped, or put back to its default: it stops.
pub struct Watch<T> {
    on: Option<Arc<Shared<T>>>,
    /// Never starts: a test says itself what is open.
    #[cfg(test)]
    off: bool,
}
impl<T> Default for Watch<T> {
    fn default() -> Self {
        Self { on: None, #[cfg(test)] off: false }
    }
}
/// The window in front is one of DarkHub.
fn in_front() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid == std::process::id()
}
#[cfg(test)]
impl<T> Watch<T> {
    pub fn off() -> Self {
        Self { on: None, off: true }
    }
}
impl<T: PartialEq + Clone + Send + 'static> Watch<T> {
    /// Called while the page is drawn: starts it once. `read` is asked at once, and then every 3 s while DarkHub is in front.
    pub fn keep(&mut self, ctx: &egui::Context, read: impl Fn() -> T + Send + 'static) {
        self.keep_if(ctx, EVERY, in_front, read);
    }
    fn keep_if(&mut self, ctx: &egui::Context, every: Duration, front: impl Fn() -> bool + Send + 'static, read: impl Fn() -> T + Send + 'static) {
        #[cfg(test)]
        if self.off {
            return;
        }
        if self.on.is_some() {
            return;
        }
        let s = Arc::new(Shared { new: Mutex::new(None), again: AtomicBool::new(true) });
        let (life, ctx) = (Arc::downgrade(&s), ctx.clone());
        self.on = Some(s);
        std::thread::spawn(move || {
            dh_core::work::quiet();
            let (mut last, mut at) = (None, Instant::now());
            // the page holds the other end
            while let Some(s) = life.upgrade() {
                if s.again.swap(false, Relaxed) || at.elapsed() >= every && front() {
                    let v = read();
                    at = Instant::now();
                    if last.as_ref() != Some(&v) {
                        last = Some(v.clone());
                        *s.new.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
                        ctx.request_repaint_of(egui::ViewportId::ROOT);
                    }
                }
                drop(s);
                std::thread::sleep(every.min(Duration::from_millis(250)));
            }
        });
    }
    /// The answer, when it is another one.
    pub fn poll(&self) -> Option<T> {
        self.on.as_ref()?.new.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
    /// Something just changed: it is asked now, whatever is in front.
    pub fn again(&self) {
        if let Some(s) = &self.on {
            s.again.store(true, Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    fn wait(what: impl Fn() -> bool) {
        let t = Instant::now();
        while !what() {
            assert!(t.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn asks_only_in_front_and_paints_only_what_changed() {
        let (ctx, paints) = (egui::Context::default(), Arc::new(AtomicU32::new(0)));
        let p = paints.clone();
        ctx.set_request_repaint_callback(move |_| _ = p.fetch_add(1, Relaxed));
        let (value, asked, front) = (Arc::new(AtomicU32::new(7)), Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)));
        let mut w = Watch::default();
        let (v, a, f) = (value.clone(), asked.clone(), front.clone());
        w.keep_if(&ctx, Duration::from_millis(10), move || f.load(Relaxed), move || { a.fetch_add(1, Relaxed); v.load(Relaxed) });
        // the first answer comes also behind a game, and then there is silence
        wait(|| asked.load(Relaxed) == 1 && paints.load(Relaxed) == 1);
        assert_eq!((w.poll(), w.poll()), (Some(7), None));
        // the window draws what was asked: until then egui does not call for it again
        for _ in 0..3 {
            ctx.run_ui(egui::RawInput::default(), |_| ()).textures_delta.clear();
        }
        paints.store(1, Relaxed);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!((asked.load(Relaxed), paints.load(Relaxed)), (1, 1));
        // in front it is asked again and again, and the same answer paints nothing
        front.store(true, Relaxed);
        wait(|| asked.load(Relaxed) > 5);
        assert_eq!((w.poll(), paints.load(Relaxed)), (None, 1));
        value.store(8, Relaxed);
        wait(|| paints.load(Relaxed) == 2);
        assert_eq!(w.poll(), Some(8));
        // after an action it is asked behind another window too
        front.store(false, Relaxed);
        std::thread::sleep(Duration::from_millis(100));
        let before = asked.load(Relaxed);
        w.again();
        wait(|| asked.load(Relaxed) == before + 1);
        // the page is gone, and the thread with it
        let life = Arc::downgrade(w.on.as_ref().unwrap());
        drop(w);
        wait(|| life.upgrade().is_none());
    }
}
