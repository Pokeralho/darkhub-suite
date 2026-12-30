//! Between the thread that copies and the window: how far it is, what it has to ask, and what it could not do. The windows of
//! Windows about files never open; the ones of `tell.rs` say the same with the face of DarkHub.
use crate::disk::{Entry, split};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    Replace,
    Skip,
    /// The one that comes gets a number.
    Both,
    /// Nothing at all is done.
    Cancel,
}
/// Two with the same name.
#[derive(Clone, Debug)]
pub struct Clash {
    pub from: Entry,
    pub there: Entry,
    /// This one counts: 1 is the last.
    pub left: usize,
    /// A folder does not take the place of a file, nor a file of a folder.
    pub same: bool,
}
/// What the window has to ask.
#[derive(Clone, Debug)]
pub enum Ask {
    Clash(Box<Clash>),
    /// These need an administrator: the first, and how many.
    Admin(PathBuf, usize),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum What {
    Copy,
    Move,
    Bin,
    Delete,
    Undo,
    #[default]
    Other,
}
#[derive(Clone, Debug, Default)]
pub struct Now {
    pub what: What,
    pub item: String,
    pub to: Option<PathBuf>,
    /// Done, and in all.
    pub size: (u64, u64),
    pub items: (u64, u64),
    /// Of one.
    pub part: f32,
    /// Bytes in a second.
    pub speed: f64,
    pub began: Option<Instant>,
    last: Option<(Instant, u64)>,
}
impl Now {
    /// Seconds to the end, once there is a speed to believe in.
    pub fn left(&self) -> Option<f64> {
        (self.speed > 1.0 && self.size.1 > self.size.0 && self.began.is_some_and(|b| b.elapsed().as_secs_f64() > 2.0)).then(|| (self.size.1 - self.size.0) as f64 / self.speed)
    }
    /// The speed of the last seconds, without jumps.
    fn walk(&mut self, at: Instant, size: u64) {
        let Some((was, bytes)) = self.last else { return self.last = Some((at, size)) };
        let s = at.duration_since(was).as_secs_f64();
        if s >= 0.25 {
            let v = size.saturating_sub(bytes) as f64 / s;
            self.speed = if self.speed > 0.0 { self.speed + (v - self.speed) * (s / 2.0).min(1.0) } else { v };
            self.last = Some((at, size));
        }
    }
}
pub struct Talk {
    pub stop: AtomicBool,
    pub hold: AtomicBool,
    /// Its work ended. Windows may keep a hand on it for longer.
    pub ended: AtomicBool,
    now: Mutex<Now>,
    ask: Mutex<Option<Ask>>,
    said: (Mutex<Option<(Answer, bool)>>, Condvar),
    woke: Mutex<Option<Instant>>,
    wake: Box<dyn Fn() + Send + Sync>,
    /// Asks nobody (tests).
    auto: Option<Answer>,
}
fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
impl Talk {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { stop: Default::default(), hold: Default::default(), ended: Default::default(), now: Default::default(), ask: Default::default(), said: Default::default(), woke: Default::default(), wake: Box::new(wake), auto: None }
    }
    #[cfg(test)]
    pub fn answers(a: Answer) -> Self {
        Self { auto: Some(a), ..Self::new(|| {}) }
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
    pub fn now(&self) -> Now {
        hold(&self.now).clone()
    }
    pub fn begin(&self, what: What, to: Option<PathBuf>) {
        *hold(&self.now) = Now { what, to, began: Some(Instant::now()), ..Default::default() };
    }
    pub fn item(&self, name: String) {
        hold(&self.now).item = name;
    }
    /// It comes back when the person lets it go on.
    pub fn progress(&self, part: f32, size: (u64, u64), items: (u64, u64)) {
        {
            let mut n = hold(&self.now);
            (n.part, n.size, n.items) = (part.clamp(0.0, 1.0), size, items);
            n.walk(Instant::now(), size.0);
        }
        self.tell();
        if self.hold.load(Relaxed) {
            while self.hold.load(Relaxed) && !self.stopped() {
                std::thread::sleep(Duration::from_millis(40));
            }
            // the time it stood still is not slowness
            hold(&self.now).last = Some((Instant::now(), size.0));
        }
    }
    fn tell(&self) {
        let mut w = hold(&self.woke);
        if w.is_none_or(|w| w.elapsed() > Duration::from_millis(80)) {
            *w = Some(Instant::now());
            (self.wake)();
        }
    }
    /// What waits for an answer.
    pub fn asked(&self) -> Option<Ask> {
        hold(&self.ask).clone()
    }
    /// `all`: also the ones that come after.
    pub fn answer(&self, a: Answer, all: bool) {
        *hold(&self.ask) = None;
        *hold(&self.said.0) = Some((a, all));
        self.said.1.notify_all();
    }
    /// Whether they may be done as administrator.
    pub fn admin(&self, first: PathBuf, many: usize) -> bool {
        self.auto.is_none() && self.ask(Ask::Admin(first, many)).0 == Answer::Replace
    }
    fn ask(&self, c: Ask) -> (Answer, bool) {
        if let Some(a) = self.auto {
            return (a, true);
        }
        *hold(&self.said.0) = None;
        *hold(&self.ask) = Some(c);
        (self.wake)();
        let mut s = hold(&self.said.0);
        loop {
            if let Some(a) = s.take() {
                return a;
            }
            if self.stopped() {
                *hold(&self.ask) = None;
                return (Answer::Cancel, true);
            }
            s = self.said.1.wait_timeout(s, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// Tells that the work ended, also when its thread fell.
pub struct End(pub std::sync::Arc<Talk>);
impl Drop for End {
    fn drop(&mut self) {
        self.0.ended.store(true, Relaxed);
    }
}

/// One file or folder, whole, to this folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub from: PathBuf,
    pub to: PathBuf,
    pub name: Option<String>,
}
impl Step {
    pub fn dest(&self) -> PathBuf {
        self.to.join(self.name.clone().map_or_else(|| self.from.file_name().unwrap_or_default().to_owned(), Into::into))
    }
}
#[derive(Default, Debug)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// What the person let go of.
    pub over: HashSet<String>,
    /// Folders that joined another one: empty once all in them moved.
    pub husks: Vec<PathBuf>,
    /// The ones they joined, of the first level.
    pub joined: Vec<PathBuf>,
}
pub fn key(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_lowercase()
}
fn there(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}
/// `a (2).txt`, or the next number that nobody has.
fn other(s: &Step, taken: &HashSet<String>) -> Step {
    let name = s.dest().file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (a, end) = if s.from.is_dir() { (&*name, "") } else { split(&name) };
    let name = (2..).map(|n| format!("{a} ({n}){end}")).find(|n| {
        let p = s.to.join(n);
        !taken.contains(&key(&p)) && !there(&p)
    });
    Step { name, ..s.clone() }
}
/// What has to be done, once the person said what happens to each that is there already. None: they gave up.
pub fn plan(l: Vec<Step>, talk: &Talk) -> Option<Plan> {
    let (mut p, mut taken, mut asks) = (Plan::default(), HashSet::new(), vec![]);
    let mut next: Vec<(Step, bool)> = l.into_iter().rev().map(|s| (s, true)).collect();
    while let Some((s, top)) = next.pop() {
        if talk.stopped() {
            return None;
        }
        let to = s.dest();
        // two that come with the same name, or one beside itself: nothing of the person is lost
        if taken.contains(&key(&to)) || key(&to) == key(&s.from) {
            let s = other(&s, &taken);
            taken.insert(key(&s.dest()));
            p.steps.push(s);
            continue;
        }
        let real = |p: &Path| std::fs::symlink_metadata(p).ok().map(|m| m.is_dir());
        match (real(&s.from), real(&to)) {
            (Some(true), Some(true)) => {
                p.husks.push(s.from.clone());
                if top {
                    p.joined.push(to.clone());
                }
                let mut inside: Vec<PathBuf> = std::fs::read_dir(&s.from).into_iter().flatten().flatten().map(|e| e.path()).collect();
                inside.sort_by(|a, b| b.cmp(a));
                next.extend(inside.into_iter().map(|from| (Step { from, to: to.clone(), name: None }, false)));
            }
            (Some(a), Some(b)) => {
                taken.insert(key(&to));
                asks.push((s, a == b));
            }
            // new there, or not here any more: Windows says so
            _ => {
                taken.insert(key(&to));
                p.steps.push(s);
            }
        }
    }
    let (many, mut all) = (asks.len(), None);
    for (n, (s, same)) in asks.into_iter().enumerate() {
        let to = s.dest();
        let a = match all {
            Some(a) => a,
            None => {
                let (Some(from), Some(there)) = (Entry::now(&s.from), Entry::now(&to)) else {
                    p.steps.push(s); // gone meanwhile
                    continue;
                };
                let (a, every) = talk.ask(Ask::Clash(Box::new(Clash { from, there, left: many - n, same })));
                all = every.then_some(a);
                a
            }
        };
        match a {
            Answer::Cancel => return None,
            Answer::Skip => {}
            Answer::Replace if same => {
                p.over.insert(key(&to));
                p.steps.push(s);
            }
            Answer::Replace | Answer::Both => {
                let s = other(&s, &taken);
                taken.insert(key(&s.dest()));
                p.steps.push(s);
            }
        }
    }
    Some(p)
}

/// The programs that have it open.
pub fn holders(p: &Path) -> Vec<String> {
    use windows::Win32::System::RestartManager::*;
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    let mut l = vec![];
    unsafe {
        let (mut s, mut id) = (0, [0u16; CCH_RM_SESSION_KEY as usize + 1]);
        if RmStartSession(&mut s, None, PWSTR(id.as_mut_ptr())).is_err() {
            return l;
        }
        let f = HSTRING::from(p.as_os_str());
        if RmRegisterResources(s, Some(&[PCWSTR(f.as_ptr())]), None, None).is_ok() {
            let mut v = vec![RM_PROCESS_INFO::default(); 16];
            let (mut need, mut n, mut why) = (0, v.len() as u32, 0);
            if RmGetList(s, &mut need, &mut n, Some(v.as_mut_ptr()), &mut why).is_ok() {
                for i in v.iter().take(n as usize) {
                    let name = String::from_utf16_lossy(&i.strAppName);
                    let name = name.trim_end_matches('\0').split('\0').next().unwrap_or_default().trim().to_string();
                    if !name.is_empty() && !l.contains(&name) {
                        l.push(name);
                    }
                }
            }
        }
        let _ = RmEndSession(s);
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::tests::Temp;

    fn steps(t: &Temp, l: &[&str], to: &str) -> Vec<Step> {
        l.iter().map(|f| Step { from: t.0.join(f), to: t.0.join(to), name: None }).collect()
    }
    fn names(t: &Temp, p: &Plan) -> Vec<String> {
        p.steps.iter().map(|s| s.dest().strip_prefix(&t.0).unwrap().display().to_string().replace('\\', "/")).collect()
    }
    #[test]
    fn each_answer_makes_its_plan() {
        let t = Temp::new("plan").with(&["d/", "d/a.txt", "d/b.txt", "d/in/", "d/in/c.txt", "n.txt", "a.txt", "to/", "to/d/", "to/d/a.txt", "to/d/in/", "to/d/in/c.txt", "to/a.txt", "to/a (2).txt"]);
        let go = |a| plan(steps(&t, &["d", "n.txt", "a.txt"], "to"), &Talk::answers(a));
        let p = go(Answer::Replace).unwrap();
        assert_eq!(names(&t, &p), ["to/d/b.txt", "to/n.txt", "to/d/a.txt", "to/d/in/c.txt", "to/a.txt"]);
        assert_eq!((p.over.len(), p.husks.len(), p.joined.len()), (3, 2, 1));
        assert_eq!(names(&t, &go(Answer::Skip).unwrap()), ["to/d/b.txt", "to/n.txt"]);
        let p = go(Answer::Both).unwrap();
        assert_eq!(names(&t, &p), ["to/d/b.txt", "to/n.txt", "to/d/a (2).txt", "to/d/in/c (2).txt", "to/a (3).txt"]);
        assert!(p.over.is_empty() && go(Answer::Cancel).is_none());
    }
    #[test]
    fn a_folder_never_takes_the_place_of_a_file_nor_one_that_comes_of_another() {
        let t = Temp::new("plan2").with(&["x/", "x/k/", "x/k/z.txt", "y/", "y/a.txt", "x/a.txt", "to/", "to/k"]);
        let p = plan(steps(&t, &["x/k", "x/a.txt", "y/a.txt"], "to"), &Talk::answers(Answer::Replace)).unwrap();
        assert_eq!(names(&t, &p), ["to/a.txt", "to/a (2).txt", "to/k (2)"]);
        assert!(p.over.is_empty());
        // beside itself
        assert_eq!(names(&t, &plan(steps(&t, &["x/a.txt"], "x"), &Talk::answers(Answer::Replace)).unwrap()), ["x/a (2).txt"]);
    }
    #[test]
    fn it_waits_for_the_answer_and_for_no_one_after_it_was_stopped() {
        let t = std::sync::Arc::new(Temp::new("plan3").with(&["a.txt", "b.txt", "c.txt", "to/", "to/a.txt", "to/b.txt", "to/c.txt"]));
        let talk = std::sync::Arc::new(Talk::new(|| {}));
        let go = || {
            let (t, talk) = (t.clone(), talk.clone());
            std::thread::spawn(move || plan(steps(&t, &["a.txt", "b.txt", "c.txt"], "to"), &talk).map(|p| names(&t, &p)))
        };
        let wait = || loop {
            if let Some(Ask::Clash(c)) = talk.asked() { break c }
            std::thread::sleep(Duration::from_millis(5));
        };
        let h = go();
        let c = wait();
        assert_eq!((&*c.from.name, c.left, c.same), ("a.txt", 3, true));
        talk.answer(Answer::Replace, false);
        assert_eq!(wait().left, 2);
        talk.answer(Answer::Skip, true);
        assert_eq!(h.join().unwrap().unwrap(), ["to/a.txt"]);
        let h = go();
        wait();
        talk.stop.store(true, Relaxed);
        assert!(h.join().unwrap().is_none() && talk.asked().is_none());
    }
    #[test]
    fn the_speed_does_not_jump_and_the_time_left_waits_for_it() {
        let mut n = Now { size: (0, 1000), began: Some(Instant::now()), ..Default::default() };
        let at = Instant::now();
        n.walk(at, 0);
        n.walk(at + Duration::from_secs(1), 100);
        assert_eq!(n.speed, 100.0);
        n.walk(at + Duration::from_secs(2), 500);
        assert!(n.speed > 200.0 && n.speed < 300.0, "{}", n.speed);
        n.size.0 = 500;
        assert!(n.left().is_none(), "too soon to tell");
        n.began = at.checked_sub(Duration::from_secs(5));
        assert!(n.left().is_some_and(|s| (1.0..3.0).contains(&s)));
    }
    #[test]
    fn who_has_it_open() {
        let t = Temp::new("held").with(&["a.txt"]);
        assert!(holders(&t.0.join("a.txt")).is_empty());
        let _f = std::fs::File::open(t.0.join("a.txt")).unwrap();
        assert_eq!(holders(&t.0.join("a.txt")).len(), 1);
    }
}
