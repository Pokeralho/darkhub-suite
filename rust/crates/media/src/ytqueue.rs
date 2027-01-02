//! The queue of the downloads: what waits, what goes on now, and the rest it takes when YouTube refuses this connection. Asking
//! again at once is what keeps it refused, so the whole queue leaves YouTube alone for a while and goes back to it by itself. It is
//! on the disk too: what was not finished goes on the next time DarkHub opens.
use crate::ytdlp::{self, Options, Progress};
use dh_core::settings;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const FILE: &str = "youtube-queue";
const LONGEST: u64 = 4 * 3600;

/// One download, with the choices as they were when it was asked for.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Queued {
    pub id: u32,
    pub url: String,
    pub title: String,
    /// What it will be: "1080p · MP4".
    pub what: String,
    pub o: Options,
}
/// Until when YouTube is left alone (seconds since 1970), and how many times in a row it refused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rest {
    pub until: u64,
    times: u32,
}
impl Rest {
    /// Half an hour, one, two and then always four.
    fn longer(self, now: u64) -> Self {
        Self { until: now + LONGEST.min(1800 << self.times.min(3)), times: self.times.saturating_add(1) }
    }
    /// With the clock of the PC put back, it does not last for more than it would.
    pub fn on(self, now: u64) -> bool {
        (1..=LONGEST).contains(&self.until.saturating_sub(now))
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    rest: Rest,
    list: Vec<Queued>,
}
#[derive(Default)]
struct Now {
    task: Option<Queued>,
    stop: Arc<AtomicBool>,
}
/// What the thread of the downloads and the screen share: the queue goes on with another page on the screen or none.
/// Who takes more than one lock takes them in this order.
#[derive(Default)]
pub struct Line {
    now: Mutex<Now>,
    waiting: Mutex<VecDeque<Queued>>,
    rest: Mutex<Rest>,
    pub progress: Mutex<Progress>,
    /// DarkHub is closing: what is on the disk is how it was before.
    closed: AtomicBool,
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
pub fn unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
impl Line {
    pub fn add(&self, q: Queued) {
        lock(&self.waiting).push_back(q);
        self.save();
    }
    /// The next one. `None`: nothing is left. `Some(None)`: what is left waits for YouTube.
    #[expect(clippy::type_complexity)]
    pub fn take(&self, at: u64) -> Option<Option<(Queued, Arc<AtomicBool>)>> {
        // the locks together: what left the queue can already be stopped
        let (mut now, mut l) = (lock(&self.now), lock(&self.waiting));
        *now = Now::default();
        if l.is_empty() {
            return None;
        }
        let rests = lock(&self.rest).on(at);
        let n = l.iter().position(|q| !rests || !ytdlp::youtube(&q.url));
        Some(n.and_then(|n| l.remove(n)).map(|q| {
            now.task = Some(q.clone());
            (q, now.stop.clone())
        }))
    }
    /// YouTube refused it: it goes back to the front, and the rest begins. False: the person gave up on it meanwhile.
    pub fn later(&self, q: Queued, at: u64) -> bool {
        let mut now = lock(&self.now);
        if now.stop.load(Relaxed) {
            return false;
        }
        now.task = None;
        lock(&self.waiting).push_front(q);
        let mut r = lock(&self.rest);
        *r = r.longer(at);
        true
    }
    /// A search was refused: a download would be too.
    pub fn refused(&self, at: u64) {
        let mut r = lock(&self.rest);
        if !r.on(at) {
            *r = r.longer(at);
        }
    }
    /// YouTube answers again, or the person wants to try now.
    pub fn wake(&self) {
        *lock(&self.rest) = Rest::default();
    }
    pub fn rest(&self) -> Option<u64> {
        Some(*lock(&self.rest)).filter(|r| r.on(unix())).map(|r| r.until)
    }
    /// Takes it off, wherever it is.
    pub fn off(&self, id: u32) {
        self.stop(id);
        lock(&self.waiting).retain(|q| q.id != id);
        self.stop(id); // it may have begun in this very moment
        self.save();
    }
    pub fn stop(&self, id: u32) {
        let now = lock(&self.now);
        if now.task.as_ref().is_some_and(|q| q.id == id) {
            now.stop.store(true, Relaxed);
        }
    }
    pub fn stopping(&self, id: u32) -> bool {
        let now = lock(&self.now);
        now.task.as_ref().is_some_and(|q| q.id == id) && now.stop.load(Relaxed)
    }
    pub fn working(&self) -> bool {
        lock(&self.now).task.is_some()
    }
    /// The thread ended by an error of its own.
    pub fn died(&self) {
        *lock(&self.now) = Now::default();
    }
    pub fn waiting(&self) -> usize {
        lock(&self.waiting).len()
    }
    pub fn close(&self) {
        self.closed.store(true, Relaxed);
        let now = lock(&self.now);
        lock(&self.waiting).clear();
        now.stop.store(true, Relaxed);
    }
    fn kept(&self) -> Kept {
        let (now, l) = (lock(&self.now), lock(&self.waiting));
        Kept { rest: *lock(&self.rest), list: now.task.iter().chain(&*l).cloned().collect() }
    }
    pub fn save(&self) {
        if !cfg!(test) && !self.closed.load(Relaxed) {
            settings::save_later(FILE, &self.kept());
        }
    }
    /// What was not finished the last time.
    pub fn load(&self) -> Vec<Queued> {
        self.restore(settings::load(FILE))
    }
    fn restore(&self, k: Kept) -> Vec<Queued> {
        let l: Vec<Queued> = k.list.into_iter().filter(|q| ytdlp::clean_url(&q.url).as_ref() == Some(&q.url)).zip(1..).map(|(q, id)| Queued { id, ..q }).collect();
        *lock(&self.rest) = k.rest;
        lock(&self.waiting).extend(l.iter().cloned());
        l
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn q(id: u32, url: &str) -> Queued {
        Queued { id, url: url.into(), title: format!("t{id}"), ..Default::default() }
    }
    const YT: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";

    #[test]
    fn a_refused_download_waits_longer_each_time_and_the_other_sites_go_on() {
        let l = Line::default();
        [q(1, YT), q(2, YT), q(3, "https://vimeo.com/1")].into_iter().for_each(|x| l.add(x));
        let (one, _) = l.take(100).unwrap().unwrap();
        assert!(one.id == 1 && l.working() && l.later(one, 100) && !l.working());
        assert_eq!(l.take(101).unwrap().unwrap().0.id, 3, "only YouTube rests");
        assert!(l.take(1899).unwrap().is_none(), "the others of YouTube are not asked for either");
        let (one, _) = l.take(1900).unwrap().unwrap();
        assert_eq!(one.id, 1);
        l.later(one, 2000);
        assert!(l.take(2000 + 3599).unwrap().is_none() && l.take(2000 + 3600).unwrap().is_some());
        let r = (0..9).fold(Rest::default(), |r, _| r.longer(0));
        assert!(r.until == LONGEST && r.on(0) && !r.on(LONGEST) && !Rest { until: LONGEST * 9, times: 1 }.on(0));
    }
    #[test]
    fn who_wants_it_now_has_it_now_and_who_gave_up_does_not_get_it_back() {
        let l = Line::default();
        l.add(q(1, YT));
        l.refused(100);
        let r = *lock(&l.rest);
        l.refused(200);
        assert!(*lock(&l.rest) == r && l.take(200).unwrap().is_none());
        l.wake();
        let (one, stop) = l.take(200).unwrap().unwrap();
        l.off(1);
        assert!(stop.load(Relaxed) && l.stopping(1) && !l.later(one, 300) && l.waiting() == 0);
        assert!(l.take(300).is_none());
    }
    #[test]
    fn what_was_not_finished_comes_back() {
        let l = Line::default();
        let o = Options { playlist: true, items: "1-3".into(), from: "1:00".into(), seconds: 84.0, known: "secret".into(), ..Default::default() };
        l.add(Queued { o, ..q(7, YT) });
        l.add(q(9, "https://x.com/a"));
        l.refused(unix());
        let b = serde_json::to_string(&l.kept()).unwrap();
        assert!(!b.contains("secret"));
        let n = Line::default();
        let back = n.restore(serde_json::from_str(&b).unwrap());
        assert_eq!(back.iter().map(|q| q.id).collect::<Vec<_>>(), [1, 2]);
        assert!(back[0].o.playlist && back[0].o.items == "1-3" && back[0].o.from == "1:00" && back[0].o.seconds == 84.0);
        assert!(n.rest().is_some() && n.waiting() == 2);
        // the one that was going on is there too; a file that somebody changed does not bring just anything
        n.take(u64::MAX);
        assert_eq!(n.kept().list.len(), 2);
        assert!(Line::default().restore(Kept { list: vec![q(1, "file:///c:/x"), q(2, "--exec x")], ..Default::default() }).is_empty());
    }
}
