//! Work on other threads that hands over its result in pieces, so that a page shows each one as soon as it is known.
//! For work with one answer there is `ui::Job`.
use eframe::egui::{Context, ViewportId};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};

/// Where the work leaves its pieces.
pub struct Out<T> {
    tx: Option<Sender<T>>,
    stop: Arc<AtomicBool>,
    died: Arc<AtomicBool>,
    ctx: Context,
}
impl<T> Out<T> {
    /// False when nobody waits for it any more: the work can end.
    pub fn send(&self, piece: T) -> bool {
        let there = self.tx.as_ref().is_some_and(|tx| tx.send(piece).is_ok()) && !self.stopped();
        // pieces come by the thousand, and drawing thirty times a second is enough to see them arrive
        self.ctx.request_repaint_after_for(std::time::Duration::from_millis(33), ViewportId::ROOT);
        there
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
    /// The same, for functions that take a flag (`proc::run`).
    pub fn flag(&self) -> &AtomicBool {
        &self.stop
    }
}
impl<T> Drop for Out<T> {
    fn drop(&mut self) {
        self.died.store(std::thread::panicking(), Relaxed);
        self.tx = None; // before the frame, so that it already sees the end
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }
}

/// The page keeps this and what already arrived. Starting again or dropping it stops the work.
pub struct Stream<T>(Option<(Receiver<T>, Arc<AtomicBool>)>, Arc<AtomicBool>);
impl<T> Default for Stream<T> {
    fn default() -> Self {
        Self(None, Default::default())
    }
}
impl<T: Send + 'static> Stream<T> {
    pub fn start(&mut self, ctx: &Context, work: impl FnOnce(&Out<T>) + Send + 'static) {
        self.stop();
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.1 = Default::default();
        let out = Out { tx: Some(tx), stop: stop.clone(), died: self.1.clone(), ctx: ctx.clone() };
        std::thread::spawn(move || work(&out));
        self.0 = Some((rx, stop));
    }
}
impl<T> Stream<T> {
    /// Until the last piece was taken by `poll`.
    pub fn running(&self) -> bool {
        self.0.is_some()
    }
    /// The last work stopped by an error of its own: what arrived is not all there is, and must not be shown as if it were.
    pub fn died(&self) -> bool {
        self.1.load(Relaxed)
    }
    /// What arrived since the last call.
    pub fn poll(&mut self) -> Vec<T> {
        let mut l = vec![];
        while let Some((rx, _)) = &self.0 {
            match rx.try_recv() {
                Ok(x) => l.push(x),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.0 = None,
            }
        }
        l
    }
    /// What was still to come is thrown away.
    pub fn stop(&mut self) {
        if let Some((_, stop)) = self.0.take() {
            stop.store(true, Relaxed);
        }
    }
}
impl<T> Drop for Stream<T> {
    fn drop(&mut self) {
        self.stop();
    }
}

/// This thread gives way to the window, to games and to whatever the person is doing.
pub fn quiet() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

/// `f` on each item, on a few threads that give way. Returns when all are done; ends early when `f` says false.
pub fn each<T: Send>(items: Vec<T>, threads: usize, f: impl Fn(T) -> bool + Sync) {
    let (threads, next) = (threads.clamp(1, items.len().max(1)), Mutex::new(items.into_iter()));
    let go = AtomicBool::new(true);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                quiet();
                while go.load(Relaxed) {
                    let one = next.lock().unwrap_or_else(|e| e.into_inner()).next();
                    let Some(one) = one else { return };
                    if !f(one) {
                        go.store(false, Relaxed);
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait<T>(s: &mut Stream<T>) -> Vec<T> {
        let (t, mut l) = (Instant::now(), vec![]);
        while s.running() && t.elapsed() < Duration::from_secs(5) {
            l.extend(s.poll());
            std::thread::sleep(Duration::from_millis(2));
        }
        l
    }
    #[test]
    fn pieces_arrive_in_order_and_the_end_is_known() {
        let mut s = Stream::default();
        assert!(!s.running());
        s.start(&Context::default(), |out| (0..5).for_each(|n| _ = out.send(n)));
        assert_eq!((wait(&mut s), s.running(), s.died()), (vec![0, 1, 2, 3, 4], false, false));
        s.start(&Context::default(), |out| {
            out.send(9);
            panic!("a mistake in the work, on purpose");
        });
        assert_eq!((wait(&mut s), s.running(), s.died()), (vec![9], false, true));
        s.start(&Context::default(), |_| {});
        assert_eq!((wait(&mut s), s.died()), (vec![], false));
    }
    #[test]
    fn a_new_start_stops_the_old_work_and_drops_its_pieces() {
        let ended = Arc::new(AtomicBool::new(false));
        let (e, mut s) = (ended.clone(), Stream::default());
        s.start(&Context::default(), move |out| {
            while out.send(1) {
                std::thread::sleep(Duration::from_millis(1));
            }
            e.store(true, Relaxed);
        });
        s.start(&Context::default(), |out| _ = out.send(2));
        assert_eq!(wait(&mut s), [2]);
        let t = Instant::now();
        while !ended.load(Relaxed) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(ended.load(Relaxed));
    }
    #[test]
    fn each_item_once_and_an_early_end() {
        let sum = std::sync::atomic::AtomicU32::new(0);
        each((1..=100).collect(), 4, |n| { sum.fetch_add(n, Relaxed); true });
        assert_eq!(sum.load(Relaxed), 5050);
        let done = std::sync::atomic::AtomicU32::new(0);
        each((0..1000).collect(), 2, |_: i32| done.fetch_add(1, Relaxed) < 3);
        assert!(done.load(Relaxed) < 10);
    }
}
