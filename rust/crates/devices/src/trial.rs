//! A change of the screen that nobody could undo if the picture went black: it lasts fifteen seconds unless the person says that
//! they see it. Its own thread counts, so it goes back with the page closed or the window hidden too. Until the answer Windows
//! has not kept the new mode (a restart brings the old one), and a note on the disk undoes it at the next start if DarkHub died.
use crate::screen::{self, Mode, No};
use dh_core::settings;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const WAIT: Duration = Duration::from_secs(15);
const NOTE: &str = "display-trial";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum What {
    Mode { was: Mode, now: Mode },
    Hdr { was: bool, now: bool },
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    pub name: String,
    pub what: What,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Kept,
    /// The person said no, or said nothing.
    Back,
    /// Windows refused it: nothing changed.
    Refused(No),
    /// It was not possible to write the note: nothing was changed.
    NoNote,
    /// It should have gone back, and Windows did not do it.
    Stuck(No),
}
#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Rest,
    /// Windows is changing it; the screen may be black for some seconds.
    Applying,
    Asking(Change, Instant),
    Ended(Change, End),
}

/// What a screen can do. The tests have one of their own.
pub trait Screens: Send + Sync + 'static {
    fn put(&self, c: &Change, new: bool, keep: bool) -> Result<(), No>;
    fn is(&self, c: &Change, new: bool) -> bool;
    fn note(&self, c: Option<&Change>) -> bool;
}
pub struct Windows;
impl Screens for Windows {
    fn put(&self, c: &Change, new: bool, keep: bool) -> Result<(), No> {
        match c.what {
            // the number of the screen may have changed meanwhile
            What::Mode { was, now } => screen::set(&screen::gdi_of(&c.path).ok_or(No(-5))?, if new { now } else { was }, keep),
            // Windows has nothing in between for this one: it is kept from the start, and the note is what brings it back
            What::Hdr { was, now } => if keep { Ok(()) } else { screen::set_hdr(&c.path, if new { now } else { was }) },
        }
    }
    fn is(&self, c: &Change, new: bool) -> bool {
        match c.what {
            What::Mode { was, now } => {
                let want = if new { now } else { was };
                // 59.94 may come back as 59 or 60
                screen::gdi_of(&c.path).and_then(|g| screen::current(&g)).is_some_and(|m| m.size() == want.size() && m.hz.abs_diff(want.hz) <= 1)
            }
            What::Hdr { was, now } => screen::hdr(&c.path) == Some(if new { now } else { was }),
        }
    }
    fn note(&self, c: Option<&Change>) -> bool {
        settings::save(NOTE, &c).is_ok()
    }
}

struct Inner {
    state: Mutex<State>,
    /// The person answered, or DarkHub is closing.
    answer: Mutex<Option<bool>>,
    bell: Condvar,
    windows: Box<dyn Screens>,
}
#[derive(Clone)]
pub struct Trial(Arc<Inner>);
impl Default for Trial {
    fn default() -> Self {
        Self::with(Windows)
    }
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Trial {
    pub fn with(w: impl Screens) -> Self {
        Self(Arc::new(Inner { state: Mutex::default(), answer: Mutex::default(), bell: Condvar::new(), windows: Box::new(w) }))
    }
    pub fn state(&self) -> State {
        lock(&self.0.state).clone()
    }
    pub fn busy(&self) -> bool {
        matches!(*lock(&self.0.state), State::Applying | State::Asking(..))
    }
    /// The end was shown.
    pub fn seen(&self) {
        let mut s = lock(&self.0.state);
        if matches!(*s, State::Ended(..)) {
            *s = State::Rest;
        }
    }
    pub fn answer(&self, keep: bool) {
        *lock(&self.0.answer) = Some(keep);
        self.0.bell.notify_all();
    }
    /// One at a time: another one waits for the answer to this.
    pub fn start(&self, c: Change, wait: Duration, wake: impl Fn() + Send + 'static) {
        {
            let mut s = lock(&self.0.state);
            if matches!(*s, State::Applying | State::Asking(..)) {
                return;
            }
            *s = State::Applying;
        }
        *lock(&self.0.answer) = None;
        let me = self.clone();
        std::thread::spawn(move || {
            wake();
            let end = me.run(&c, wait, &wake);
            *lock(&me.0.state) = State::Ended(c, end);
            wake();
        });
    }
    fn run(&self, c: &Change, wait: Duration, wake: &dyn Fn()) -> End {
        let w = &self.0.windows;
        if !w.note(Some(c)) {
            return End::NoNote;
        }
        if let Err(e) = w.put(c, true, false) {
            w.note(None);
            return End::Refused(e);
        }
        *lock(&self.0.state) = State::Asking(c.clone(), Instant::now() + wait);
        wake();
        let given = lock(&self.0.answer);
        let given = self.0.bell.wait_timeout_while(given, wait, |a| a.is_none()).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        let yes = *given == Some(true);
        drop(given);
        *lock(&self.0.state) = State::Applying;
        wake();
        // what Windows says that it did is not enough: it must be so
        if yes && w.put(c, true, true).is_ok() && w.is(c, true) {
            w.note(None);
            return End::Kept;
        }
        self.back(c)
    }
    fn back(&self, c: &Change) -> End {
        let w = &self.0.windows;
        let mut last = No(-1);
        for n in 0..3 {
            if n > 0 {
                std::thread::sleep(Duration::from_millis(400)); // the driver may still be busy with the change
            }
            match w.put(c, false, false) {
                Ok(()) if w.is(c, false) => {
                    w.note(None);
                    return End::Back;
                }
                Ok(()) => {}
                Err(e) => last = e,
            }
        }
        End::Stuck(last) // the note stays: the next start tries again
    }
    /// DarkHub is closing: without an answer it goes back.
    pub fn leave(&self) -> Option<Box<dyn FnOnce() + Send>> {
        self.busy().then(|| {
            let me = self.clone();
            Box::new(move || {
                me.answer(false);
                let t = Instant::now();
                while me.busy() && t.elapsed() < Duration::from_secs(8) {
                    std::thread::sleep(Duration::from_millis(30));
                }
            }) as _
        })
    }
    /// At the start, away from the window: the note of a copy of DarkHub that died. True: something went back.
    pub fn recover(&self) -> bool {
        let Some(c) = settings::load::<Option<Change>>(NOTE) else { return false };
        // after a restart Windows already brought the old mode, and what is there now may be a choice of the person
        if !self.0.windows.is(&c, true) {
            self.0.windows.note(None);
            return false;
        }
        self.back(&c) == End::Back
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    /// What Windows shows, what it kept, the note, and what it refuses.
    #[derive(Default)]
    struct Fake {
        new: Mutex<(bool, bool, bool)>,
        refuse: bool,
        deaf: AtomicU32,
    }
    impl Screens for Arc<Fake> {
        fn put(&self, _: &Change, new: bool, keep: bool) -> Result<(), No> {
            if self.refuse {
                return Err(No(-2));
            }
            if !new && self.deaf.load(Relaxed) > 0 {
                self.deaf.fetch_sub(1, Relaxed);
                return Ok(()); // says yes and does nothing
            }
            let mut s = lock(&self.new);
            s.0 = new;
            s.1 |= keep;
            Ok(())
        }
        fn is(&self, _: &Change, new: bool) -> bool {
            lock(&self.new).0 == new
        }
        fn note(&self, c: Option<&Change>) -> bool {
            lock(&self.new).2 = c.is_some();
            true
        }
    }
    fn change() -> Change {
        Change { path: "a".into(), name: "M".into(), what: What::Mode { was: Mode { w: 1, h: 1, hz: 60 }, now: Mode { w: 1, h: 1, hz: 144 } } }
    }
    fn end(t: &Trial) -> End {
        let from = Instant::now();
        loop {
            if let State::Ended(_, e) = t.state() {
                return e;
            }
            assert!(from.elapsed() < Duration::from_secs(5), "{:?}", t.state());
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn asking(t: &Trial) {
        let from = Instant::now();
        while !matches!(t.state(), State::Asking(..)) {
            assert!(from.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn a_change_lasts_only_with_a_yes() {
        for (answer, wait, want, left) in [(Some(true), 5000, End::Kept, (true, true, false)), (Some(false), 5000, End::Back, (false, false, false)), (None, 30, End::Back, (false, false, false))] {
            let f = Arc::new(Fake::default());
            let t = Trial::with(f.clone());
            t.start(change(), Duration::from_millis(wait), || {});
            if let Some(a) = answer {
                asking(&t);
                assert_eq!(*lock(&f.new), (true, false, true), "there, not kept, and noted");
                t.answer(a);
            }
            assert_eq!((end(&t), *lock(&f.new)), (want, left));
            t.seen();
            assert!(matches!(t.state(), State::Rest));
        }
    }
    #[test]
    fn a_refusal_a_deaf_driver_and_the_end_of_the_program() {
        let f = Arc::new(Fake { refuse: true, ..Default::default() });
        let t = Trial::with(f.clone());
        t.start(change(), WAIT, || {});
        assert_eq!((end(&t), lock(&f.new).2), (End::Refused(No(-2)), false));
        let f = Arc::new(Fake { deaf: AtomicU32::new(2), ..Default::default() });
        let t = Trial::with(f.clone());
        t.start(change(), Duration::from_millis(10), || {});
        assert_eq!((end(&t), *lock(&f.new)), (End::Back, (false, false, false)));
        // it never went back: the note stays for the next start
        let f = Arc::new(Fake { deaf: AtomicU32::new(9), ..Default::default() });
        let t = Trial::with(f.clone());
        t.start(change(), Duration::from_millis(10), || {});
        assert_eq!((end(&t), *lock(&f.new)), (End::Stuck(No(-1)), (true, false, true)));
        let f = Arc::new(Fake::default());
        let t = Trial::with(f.clone());
        assert!(t.leave().is_none());
        t.start(change(), WAIT, || {});
        asking(&t);
        t.start(change(), WAIT, || {}); // a second click does nothing
        t.leave().unwrap()();
        assert_eq!(*lock(&f.new), (false, false, false));
    }

    /// The real thing: another rate or size, back by itself, kept, and undone after a crash.
    #[test]
    #[ignore]
    fn vm_a_mode_goes_back_by_itself_and_stays_when_kept() {
        dh_core::sys::only_in_vm();
        let m = screen::read().into_iter().find(|m| m.primary).unwrap();
        let Some(other) = m.modes.iter().copied().find(|x| *x != m.now && x.size() != m.now.size() && x.w >= 1024) else { return println!("NOT TESTED: this screen has one mode") };
        let c = Change { path: m.path.clone(), name: m.name.clone(), what: What::Mode { was: m.now, now: other } };
        println!("{:?} -> {other:?}", m.now);
        let t = Trial::default();
        t.start(c.clone(), Duration::from_secs(2), || {});
        asking(&t);
        assert_eq!((screen::current(&m.gdi), screen::kept(&m.gdi)), (Some(other), Some(m.now)), "there, and not kept");
        assert_eq!((end(&t), screen::current(&m.gdi)), (End::Back, Some(m.now)));
        t.start(c.clone(), WAIT, || {});
        t.answer(true);
        std::thread::sleep(Duration::from_millis(50));
        while t.busy() {
            t.answer(true);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!((end(&t), screen::current(&m.gdi), screen::kept(&m.gdi)), (End::Kept, Some(other), Some(other)));
        screen::set(&m.gdi, m.now, true).unwrap();
        // DarkHub died with the question on the screen
        assert!(Windows.note(Some(&c)) && screen::set(&m.gdi, other, false).is_ok());
        assert!(Trial::default().recover());
        assert_eq!(screen::current(&m.gdi), Some(m.now));
        assert!(!Trial::default().recover(), "the note is gone");
        // what Windows does not take changes nothing
        assert!(screen::set(&m.gdi, Mode { w: 1234, h: 777, hz: 61 }, false).is_err());
        assert_eq!(screen::current(&m.gdi), Some(m.now));
    }
}
