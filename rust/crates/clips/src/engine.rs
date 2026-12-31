//! What is wanted (a recording, the last seconds) and the one thread that makes it so: it keeps the capture alive, gives each piece
//! its sound and hands them to a joiner. The thread exists only while something is wanted.
use crate::capture::{self, Event, Plan, Run, Source};
use crate::ff::Info;
use crate::files::{self, Clip, Pieces};
use crate::joiner::Joiner;
use crate::ring::{self, Piece, Ring};
use crate::sound::{self, Clock, Frame, RATE, Track};
use crate::trim::{self, Do};
use crate::grab::slow;
use crate::{R, Say, ff, keys, lock, say};
use dh_core::{proc, settings, sys};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const SECONDS: [u32; 5] = [15, 30, 60, 120, 300];
pub const FPS: [u32; 3] = [30, 60, 120];
pub const LINES: [u32; 3] = [0, 1080, 720];
const NAME: &str = "clips";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    pub replay: bool,
    pub seconds: u32,
    /// Of `capture::Target`; empty for the main one.
    pub monitor: String,
    pub fps: u32,
    /// 0: as the screen.
    pub lines: u32,
    pub quality: u8,
    pub sound: bool,
    /// 0: no. 1: with the sound of the PC. 2: on its own track.
    pub mic: u8,
    pub record_key: String,
    pub replay_key: String,
    /// The shortcut to record works also with nothing on.
    pub watch: bool,
    pub folder: PathBuf,
    pub cue: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self { replay: false, seconds: 30, monitor: String::new(), fps: 60, lines: 0, quality: 1, sound: true, mic: 0, record_key: "Ctrl+Shift+F7".into(), replay_key: "Ctrl+Shift+F8".into(), watch: false, folder: files::home(), cue: true }
    }
}
impl Config {
    /// A file changed by hand cannot ask for what does not exist.
    fn sane(mut self) -> Self {
        let d = Self::default();
        let one = |v: &mut u32, of: &[u32], or: u32| if !of.contains(v) { *v = or };
        one(&mut self.seconds, &SECONDS, d.seconds);
        one(&mut self.fps, &FPS, d.fps);
        one(&mut self.lines, &LINES, d.lines);
        (self.quality, self.mic) = (self.quality.min(2), self.mic.min(2));
        if !self.folder.is_absolute() {
            self.folder = d.folder;
        }
        for (k, or) in [(&mut self.record_key, d.record_key), (&mut self.replay_key, d.replay_key)] {
            if !k.is_empty() && (keys::typing(k) || keys::Watch::new(k).is_none()) {
                *k = or;
            }
        }
        self
    }
    fn video(&self) -> (String, u32, u32, u8) {
        (self.monitor.clone(), self.fps, self.lines, self.quality)
    }
    /// Which sounds go in each track: the PC, the microphone.
    fn tracks(&self) -> Vec<[bool; 2]> {
        match (self.sound, self.mic) {
            (true, 1) => vec![[true, true]],
            (true, 2) => vec![[true, false], [false, true]],
            (true, _) => vec![[true, false]],
            (false, 0) => vec![],
            _ => vec![[false, true]],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Off,
    Starting,
    On,
    /// Windows does not show the screen to programs now; it goes on by itself.
    Waiting(Say),
}
/// The recording being made, for the page.
#[derive(Clone, Debug)]
pub struct Rec {
    pub since: Instant,
    pub bytes: u64,
    /// Asked to stop: the last piece is coming.
    pub ending: bool,
}
/// How the screen is being recorded.
#[derive(Clone, Debug, PartialEq)]
pub struct How {
    pub label: &'static str,
    pub on_card: bool,
    /// The pictures never leave the card.
    pub whole: bool,
    /// The PC could not keep up.
    pub slow: bool,
    /// And for that the video is smaller than what was asked for.
    pub less: bool,
    pub gdi: bool,
    pub hdr: bool,
    pub size: (u32, u32),
    pub fps: u32,
}
/// A video being finished, cut or made smaller.
#[derive(Clone, Debug)]
pub struct Doing {
    id: u64,
    pub name: String,
    pub done: f32,
    pub cancel: Arc<AtomicBool>,
    /// Asked for on the page, so it may be cancelled there.
    pub asked: bool,
}
#[derive(Default)]
pub struct State {
    pub c: Config,
    /// The recording that was asked for, by the name it will have.
    want: Option<String>,
    /// Save the last seconds: the name, and the moment it was asked for.
    save: Option<(String, Instant)>,
    session: bool,
    watching: bool,
    pub phase: Phase,
    pub rec: Option<Rec>,
    /// Seconds that can be saved now.
    pub kept: f64,
    pub how: Option<How>,
    /// The PC and the microphone.
    pub ears: [u8; 2],
    pub doing: Vec<Doing>,
    pub msg: Option<(Instant, Result<Say, Say>)>,
    /// `None`: not read yet.
    pub clips: Option<Vec<Clip>>,
    /// Shortcuts do nothing until then: one is being recorded.
    pub quiet: Option<Instant>,
}
impl State {
    pub fn recording(&self) -> bool {
        self.want.is_some() || self.rec.is_some()
    }
}

/// A drawing and a tone in the place of the screen and the sound, for the tests.
pub struct Lab {
    pub plan: Mutex<Plan>,
    /// What is heard at a sample; silence sends nothing, as Windows does.
    pub tone: fn(i64) -> Option<Frame>,
    /// A game takes the whole screen.
    pub full: bool,
}
pub struct Engine {
    pub s: Mutex<State>,
    wake: Box<dyn Fn() + Send + Sync>,
    pt: bool,
    closing: Arc<AtomicBool>,
    temp: PathBuf,
    lab: Option<Lab>,
}

impl Engine {
    /// Reads the settings. Nothing is recorded until `begin`.
    pub fn open(pt: bool, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Self::with(settings::load::<Config>(NAME).sane(), pt, std::env::temp_dir(), None, wake)
    }
    pub fn with(c: Config, pt: bool, temp: PathBuf, lab: Option<Lab>, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { s: Mutex::new(State { c, ..Default::default() }), wake: Box::new(wake), pt, closing: Arc::default(), temp, lab })
    }
    /// DarkHub opened: erases what a crash left, saves what can be saved, and goes on with what was on.
    pub fn begin(self: &Arc<Self>) {
        Pieces::sweep(&self.temp);
        let me = self.clone();
        std::thread::spawn(move || me.recover());
        if lock(&self.s).c.replay {
            let s = lock(&self.s).c.seconds;
            self.inform(&say!("A tela está sendo gravada: os últimos {} segundos ficam guardados.", "The screen is being recorded: the last {} seconds are kept.", s), false);
        }
        self.go();
    }
    fn recover(self: &Arc<Self>) {
        let dir = lock(&self.s).c.folder.clone();
        for f in files::left(&dir, files::HALF) {
            let _ = std::fs::remove_file(f); // the whole one is beside it
        }
        for f in files::left(&dir, files::PART) {
            match ff::look(&f, 0.0, 64) {
                Ok((i, _)) => {
                    let to = f.with_extension("");
                    let r = self.work(name_of(&to), false, |id, _| self.publish(id, &f, &to, &i));
                    self.tell(r.map(|_| say!("Uma gravação interrompida foi recuperada.", "An interrupted recording was recovered.")));
                }
                // without its index there was never a video in it
                Err(e) if e.1.contains("moov atom not found") || e.1.contains("Invalid data") => _ = std::fs::remove_file(&f),
                Err(_) => {}
            }
        }
        self.look();
    }

    pub fn tell(&self, m: Result<Say, Say>) {
        lock(&self.s).msg = Some((Instant::now(), m));
        (self.wake)();
    }
    /// A message of Windows, for who does not have DarkHub in front.
    fn inform(&self, m: &Say, warn: bool) {
        if self.lab.is_none() {
            let t = if self.pt { "Clipes e gravação" } else { "Clips and recording" };
            sys::notify(t, if self.pt { &m.0 } else { &m.1 }, warn);
        }
    }
    /// What went wrong on its own, away from the page.
    fn fail(&self, m: Say) {
        self.inform(&m, true);
        self.tell(Err(m));
    }
    fn front(&self) -> String {
        if self.lab.is_some() { "Test".into() } else { files::in_front(self.pt) }
    }
    fn cue(&self, up: bool) {
        if self.lab.is_none() && lock(&self.s).c.cue {
            std::thread::spawn(move || files::cue(up));
        }
    }

    pub fn set(self: &Arc<Self>, c: Config) {
        let was = {
            let mut s = lock(&self.s);
            std::mem::replace(&mut s.c, c.clone())
        };
        if self.lab.is_none() {
            settings::save_later(NAME, &c);
        }
        if c.folder != was.folder {
            let me = self.clone();
            std::thread::spawn(move || me.look());
        }
        self.go();
    }
    /// Reads the folder again.
    pub fn look(&self) {
        let dir = lock(&self.s).c.folder.clone();
        let l = files::list(&dir);
        lock(&self.s).clips = Some(l);
        (self.wake)();
    }

    pub fn record(self: &Arc<Self>) {
        let name = self.front();
        let mut s = lock(&self.s);
        if s.want.is_some() {
            return; // while the file of the last one ends, the next may already be asked for
        }
        (s.want, s.msg) = (Some(name), None);
        drop(s);
        self.cue(true);
        self.go();
        (self.wake)();
    }
    pub fn stop(&self) {
        let was = lock(&self.s).want.take();
        if was.is_some() {
            self.cue(false);
            (self.wake)();
        }
    }
    pub fn save(self: &Arc<Self>) {
        let name = self.front();
        let mut s = lock(&self.s);
        if !s.c.replay {
            drop(s);
            return self.fail(say!("Ligue \"Últimos segundos\" antes: não há nada guardado para salvar.", "Turn on \"Last seconds\" first: nothing was kept to save."));
        }
        if s.save.is_none() {
            (s.save, s.msg) = (Some((name, Instant::now())), None);
        }
    }

    /// Starts what is missing for what is wanted now.
    fn go(self: &Arc<Self>) {
        let mut s = lock(&self.s);
        if self.closing.load(Relaxed) {
            return;
        }
        if (s.want.is_some() || s.c.replay) && !std::mem::replace(&mut s.session, true) {
            s.phase = Phase::Starting;
            let me = self.clone();
            std::thread::spawn(move || {
                /// Also when it dies: the next one can start.
                struct End(Arc<Engine>);
                impl Drop for End {
                    fn drop(&mut self) {
                        let mut s = lock(&self.0.s);
                        (s.session, s.phase, s.rec, s.kept, s.how, s.ears, s.save) = (false, Phase::Off, None, 0.0, None, [sound::OFF; 2], None);
                        drop(s);
                        (self.0.wake)();
                    }
                }
                let end = End(me.clone());
                let r = me.session();
                if let Err(e) = r {
                    {
                        let mut s = lock(&me.s);
                        (s.want, s.c.replay) = (None, false);
                    }
                    me.fail(e);
                }
                drop(end);
                me.go(); // something was asked while it ended
            });
        }
        if (s.c.watch || s.c.replay || s.recording()) && self.lab.is_none() && !cfg!(test) && !std::mem::replace(&mut s.watching, true) {
            let me = Arc::downgrade(self);
            std::thread::spawn(move || watch(&me));
        }
    }

    /// One moving picture from start to end: capture, ring and recording.
    fn session(self: &Arc<Self>) -> R<()> {
        let clock = Clock::start();
        let pieces = Pieces::new(&self.temp)?;
        let (tx, rx) = channel();
        let mut w = Session { me: self, clock, dir: &pieces.dir, tx, rx, run: None, quit: None, next: 1, fails: 0, retry: 0.0, dup: false, gdi: false, began: 0.0, got: 0, all: 0, last: 0.0, part: 0, sig: None, ring: Ring::default(), rec: None, ears: [None, None], rate: 0, disk: 0.0, moved: 0.0, awake: 0.0, still: 0, patience: STILL, pictures: 0, glance: 0.0, slow: 0, on: String::new(), better: None, known: false };
        let r = w.run();
        w.leave();
        r
    }

    /// Lets the page show it, and closing wait for it.
    fn work<T>(&self, name: String, asked: bool, f: impl FnOnce(u64, &AtomicBool) -> T) -> T {
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let _busy = proc::Busy::new("um vídeo que está sendo salvo", "a video that is being saved");
        let (id, cancel) = (NEXT.fetch_add(1, Relaxed), Arc::new(AtomicBool::new(false)));
        lock(&self.s).doing.push(Doing { id, name, done: 0.0, cancel: cancel.clone(), asked });
        (self.wake)();
        struct Gone<'a>(&'a Engine, u64);
        impl Drop for Gone<'_> {
            fn drop(&mut self) {
                lock(&self.0.s).doing.retain(|d| d.id != self.1);
                (self.0.wake)();
            }
        }
        let _gone = Gone(self, id);
        f(id, &cancel)
    }
    fn done(&self, id: u64, done: f64) {
        if let Some(d) = lock(&self.s).doing.iter_mut().find(|d| d.id == id) {
            d.done = done as f32;
        }
        (self.wake)();
    }

    /// From the file being written to the finished video, with its index at the beginning. When that
    /// cannot be done now the video is good as it is, and only gets its name.
    fn publish(&self, id: u64, part: &Path, to: &Path, i: &Info) -> R<PathBuf> {
        let half = files::half_of(to);
        let size = part.metadata()?.len();
        let dir = to.parent().unwrap_or(to);
        // at closing there are nine seconds
        let time = !self.closing.load(Relaxed) || size < 300 << 20;
        let room = files::free(dir).is_none_or(|f| f > size + files::ROOM / 2);
        let never = AtomicBool::new(false);
        let cancel = if size < 300 << 20 { &never } else { &*self.closing };
        let made = time && room && trim::make(part, &half, i, &Do::Whole, cancel, |d| self.done(id, d)).is_ok();
        let to = if to.exists() { files::vacant(dir, &name_of(to)) } else { to.to_path_buf() };
        std::fs::rename(if made { &half } else { part }, &to)?;
        if made {
            std::fs::remove_file(part)?;
        }
        Ok(to)
    }

    /// The recording gets its name also when its ffmpeg failed: it is written in fragments, and what is there plays.
    fn whole(&self, id: u64, end: R<()>, part: &Path, to: &Path) -> R<PathBuf> {
        let i = ff::look(part, 0.0, 64);
        // it may have failed before the first picture, with only the beginning of the file written
        if !matches!(i, Ok((_, Some(_)))) {
            if part.metadata().is_ok_and(|m| m.len() == 0) {
                let _ = std::fs::remove_file(part);
            }
            end.clone()?;
        }
        let to = self.publish(id, part, to, &Info { seconds: 1.0, ..i?.0 })?;
        end.map(|()| to.clone()).map_err(|Say(pt, en)| {
            let name = name_of(&to);
            Say(format!("A gravação parou antes da hora. {pt} O que já estava gravado ficou salvo: {name}"), format!("The recording stopped early. {en} What was recorded is saved: {name}"))
        })
    }

    /// Cuts or shrinks a clip into a new one.
    pub fn make(self: &Arc<Self>, clip: &Path, i: &Info, what: Do) {
        let (me, clip, i) = (self.clone(), clip.to_path_buf(), i.clone());
        std::thread::spawn(move || {
            let (name, dir) = (name_of(&clip), clip.parent().unwrap_or(&clip).to_path_buf());
            let name = format!("{name} {}", if matches!(what, Do::Fit { .. }) { "10 MB" } else if me.pt { "corte" } else { "cut" });
            let (to, half) = match files::claim(&dir, &name, files::HALF) {
                Ok(l) => l,
                Err(e) => return me.tell(Err(e.into())),
            };
            let r = me.work(name_of(&to), true, |id, cancel| {
                trim::make(&clip, &half, &i, &what, cancel, |d| me.done(id, d))?;
                std::fs::rename(&half, &to)?;
                R::Ok(())
            });
            if r.is_err() {
                let _ = std::fs::remove_file(&half); // the name is free again
            }
            me.look();
            match r {
                Err(e) if e == ff::cancelled() => {}
                r => me.tell(r.map(|()| say!("Vídeo pronto: {}", "Video ready: {}", name_of(&to)))),
            }
        });
    }

    /// Finishes the files. Has nine seconds; what is not ready then is whole at the next start.
    pub fn close(&self) {
        self.closing.store(true, Relaxed);
        for d in &lock(&self.s).doing {
            if d.asked {
                d.cancel.store(true, Relaxed);
            }
        }
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(8600) && { let s = lock(&self.s); s.session || !s.doing.is_empty() } {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
fn name_of(f: &Path) -> String {
    f.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Looks at the keyboard while there is something for the shortcuts to do.
fn watch(me: &std::sync::Weak<Engine>) {
    let mut names = [String::new(), String::new()];
    let mut w = [None, None];
    loop {
        let Some(e) = me.upgrade() else { return };
        let quiet = {
            let mut s = lock(&e.s);
            if !(s.c.watch || s.c.replay || s.recording()) || e.closing.load(Relaxed) {
                s.watching = false;
                return;
            }
            let new = [&s.c.record_key, &s.c.replay_key];
            for n in 0..2 {
                if names[n] != *new[n] {
                    names[n].clone_from(new[n]);
                    w[n] = keys::Watch::new(&names[n]);
                }
            }
            s.quiet.is_some_and(|q| q > Instant::now())
        };
        let hit = w.each_mut().map(|w| w.as_mut().is_some_and(|w| w.hit(&keys::down)));
        if !quiet && hit[0] {
            let on = lock(&e.s).want.is_some();
            if on { e.stop() } else { e.record() }
        }
        if !quiet && hit[1] {
            e.save();
        }
        drop(e);
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// A sound being heard.
struct Ear {
    track: Arc<Mutex<Track>>,
    stop: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
}
impl Drop for Ear {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
/// A recording on the side of the session.
struct Tape {
    /// What was in front, and when it began: the name of the file.
    game: String,
    at: String,
    from: f64,
    until: Option<f64>,
    /// Pieces that wait for their sound.
    queue: VecDeque<(Piece, File)>,
    out: Option<Out>,
    end: f64,
    tracks: Vec<[bool; 2]>,
    _busy: proc::Busy,
}
/// The file being written now.
struct Out {
    joiner: Joiner,
    part: PathBuf,
    to: PathBuf,
    /// The first sample that was not written yet.
    heard: i64,
    piece: u32,
}
type Sig = (Source, capture::Way, (u32, u32), u32);
struct Session<'a> {
    me: &'a Arc<Engine>,
    clock: Clock,
    dir: &'a Path,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    run: Option<(Run, (String, u32, u32, u8))>,
    /// When it was asked to end.
    quit: Option<f64>,
    next: u32,
    fails: u32,
    retry: f64,
    /// Not in the best way of Windows, or in the oldest one.
    dup: bool,
    gdi: bool,
    /// How many times in a row the PC could not keep up with this size and quality.
    slow: u32,
    /// The monitor that is recorded: another one while the chosen one is not there.
    on: String,
    began: f64,
    /// Pieces of this run, and of all.
    got: u32,
    all: u32,
    /// When the last piece came.
    last: f64,
    part: u32,
    sig: Option<Sig>,
    ring: Ring,
    rec: Option<Tape>,
    ears: [Option<Ear>; 2],
    /// Bits per second at most, of the screen as it is recorded now.
    rate: u64,
    disk: f64,
    moved: f64,
    /// The last time that this thread was seen at work.
    awake: f64,
    /// Pieces in a row with the same picture in full screen, and how many are too many.
    still: u32,
    patience: u32,
    /// Pictures of this run that Windows had given when that was last seen, and when it was.
    pictures: u32,
    glance: f64,
    /// The best way failed at the beginning, and is tried again once.
    better: Option<std::thread::JoinHandle<bool>>,
    known: bool,
}
const STILL: u32 = 3;
/// By then a PC that was starting has started.
const SETTLED: f64 = 120.0;
const HEARD: f64 = 0.25;
/// A capture that could not keep up for longer than this was not too much for the PC.
const AGAIN: f64 = 120.0;
/// Frames and lines of the video after the PC could not keep up `slow` times. The first time is forgiven.
fn lighter(fps: u32, lines: u32, slow: u32) -> (u32, u32) {
    match slow {
        0 | 1 => (fps, lines),
        2 if fps > 30 => (fps / 2, lines),
        _ => (30, 720),
    }
}
fn sample(at: f64) -> i64 {
    (at * RATE as f64).round() as i64
}
impl Session<'_> {
    fn run(&mut self) -> R<()> {
        loop {
            let now = self.clock.now();
            let (c, want, saving) = { let s = lock(&self.me.s); (s.c.clone(), s.want.clone(), s.save.is_some()) };
            let closing = self.me.closing.load(Relaxed);
            // what was asked for is saved before the end
            let replay = c.replay && !closing || saving;
            // it may also have slept in the middle of something else; a disk that stopped takes less than this
            self.slept(60.0);

            match (&want, &mut self.rec) {
                (Some(name), None) if !closing => {
                    // before anything is recorded, and not when it would be lost
                    if let Err(x) = std::fs::create_dir_all(&c.folder) {
                        self.give_up(say!("A pasta dos clipes não pôde ser criada ({}): {}", "The folder of the clips could not be created ({}): {}", c.folder.display(), x), replay)?;
                        continue;
                    }
                    let at = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
                    self.rec = Some(Tape { game: name.clone(), at: at.to_string(), from: now, until: None, queue: VecDeque::new(), out: None, end: 0.0, tracks: c.tracks(), _busy: proc::Busy::new("a gravação da tela", "the recording of the screen") });
                }
                (_, Some(t)) if (want.is_none() || closing) && t.until.is_none() => t.until = Some(now),
                _ => {}
            }
            let taping = self.rec.as_ref().is_some_and(|t| t.until.is_none());
            if !replay && self.rec.is_none() {
                return Ok(());
            }
            self.hear(&c, replay);
            self.capture(&c, replay || taping, now)?;
            self.awake = self.clock.now(); // trying the encoders took its seconds
            let news = self.rx.recv_timeout(Duration::from_millis(40));
            self.slept(5.0);
            match news {
                Ok(e) => {
                    self.event(e)?;
                    while let Ok(e) = self.rx.try_recv() {
                        self.event(e)?;
                    }
                }
                Err(_) => {}
            }
            if let Err(e) = self.tape() {
                self.give_up(e, replay)?;
            }
            let keep = if replay { f64::from(c.seconds) + 2.0 } else { 0.0 };
            for f in self.ring.prune(keep, ring::room(self.rate, c.seconds)) {
                let _ = std::fs::remove_file(f); // one still being read is erased with the folder
            }
            self.save(&c);
            if now - self.disk > 2.0 {
                self.disk = now;
                if let Some(t) = &mut self.rec && t.game == files::nothing(self.me.pt) && sys::in_use().full_screen {
                    t.game = self.me.front();
                }
                for d in [&*self.dir, &*c.folder] {
                    if files::free(d).is_some_and(|f| f < files::ROOM) {
                        let d = d.ancestors().last().unwrap_or(d).display();
                        return Err(if self.rec.is_some() {
                            say!("Menos de 2 GB livres em {}: a gravação parou, e o que já estava gravado ficou salvo.", "Less than 2 GB free on {}: the recording stopped, and what was recorded is saved.", d)
                        } else {
                            say!("Menos de 2 GB livres em {}: os últimos segundos foram desligados e não ficou nada guardado. Libere espaço e ligue de novo.", "Less than 2 GB free on {}: the last seconds were turned off and nothing was kept. Free some space and turn them on again.", d)
                        });
                    }
                }
            }
            self.show(replay);
        }
    }
    /// Nobody wants hours of the same picture: after the PC slept, the capture begins again from now.
    fn slept(&mut self, most: f64) {
        let was = std::mem::replace(&mut self.awake, self.clock.now());
        if self.awake - was > most && was > 0.0 && let Some((r, _)) = &self.run {
            r.kill();
        }
    }
    /// The recording cannot be made. Alone, everything ends; the last seconds go on without it.
    fn give_up(&mut self, why: Say, replay: bool) -> R<()> {
        if !replay {
            return Err(why);
        }
        let mut s = lock(&self.me.s);
        (s.want, s.rec, self.rec) = (None, None, None);
        drop(s);
        self.me.fail(why);
        Ok(())
    }
    /// The microphone and the PC are heard only while something wants them.
    fn hear(&mut self, c: &Config, replay: bool) {
        let keep = if replay { f64::from(c.seconds) + 15.0 } else { 30.0 };
        for (n, want) in [c.sound, c.mic > 0].into_iter().enumerate() {
            match (&self.ears[n], want) {
                (None, true) => {
                    let e = Ear { track: Arc::new(Mutex::new(Track::new(keep))), stop: Arc::default(), state: Arc::default() };
                    match &self.me.lab {
                        None => sound::listen(n == 1, self.clock, e.track.clone(), e.state.clone(), e.stop.clone()),
                        Some(l) => pretend(l.tone, self.clock, e.track.clone(), e.stop.clone()),
                    }
                    self.ears[n] = Some(e);
                }
                (Some(_), false) => self.ears[n] = None,
                (Some(e), true) => lock(&e.track).keep(keep),
                _ => {}
            }
        }
    }
    fn sound(&self, tracks: &[[bool; 2]], from: i64, to: i64) -> Vec<Vec<u8>> {
        tracks.iter().map(|t| {
            let mut all = vec![[0; 2]; (to - from).max(0) as usize];
            for e in self.ears.iter().zip(t).filter(|e| *e.1).filter_map(|e| e.0.as_ref()) {
                sound::mix(&mut all, &lock(&e.track).take(from, to));
            }
            sound::bytes(&all)
        }).collect()
    }

    fn capture(&mut self, c: &Config, wanted: bool, now: f64) -> R<()> {
        if let Some((r, with)) = &mut self.run {
            if self.quit.is_none() && (!wanted || *with != c.video() && self.me.lab.is_none()) {
                r.quit();
                (self.quit, self.slow) = (Some(now), 0);
            }
            let silent = now - self.last.max(self.began) > if self.all == 0 { 20.0 } else { 8.0 };
            if self.quit.is_some_and(|q| now - q > 3.0) || silent {
                r.kill();
            }
            // the old way of Windows does not notice another resolution, and nobody says that the chosen monitor came back
            let other = !c.monitor.is_empty() && self.on != c.monitor;
            if self.me.lab.is_none() && (self.gdi || other) && now - self.moved > if self.gdi { 2.0 } else { 10.0 } {
                self.moved = now;
                let (all, at) = (capture::targets(), &r.plan.source);
                if capture::back(&all, &c.monitor, &self.on) || self.gdi && capture::choose(&all, &c.monitor).is_some_and(|t| *at != Source::Gdi(t.at)) {
                    r.quit();
                    self.quit.get_or_insert(now);
                }
            }
            // not in the middle of a recording: it would be cut in two
            if !self.known && self.better.is_none() && self.me.lab.is_none() && !self.gdi && !r.plan.way.card && now > SETTLED {
                self.better = capture::choose(&capture::targets(), &c.monitor).map(|t| capture::better(t, r.plan.clone()));
            } else if self.rec.is_none() && self.quit.is_none() && self.better.as_ref().is_some_and(std::thread::JoinHandle::is_finished) {
                self.known = true;
                if self.better.take().is_some_and(|b| b.join().unwrap_or(false)) {
                    r.quit();
                    self.quit = Some(now);
                }
            }
            return Ok(());
        }
        if !wanted || now < self.retry {
            return Ok(());
        }
        let plan = if let Some(l) = &self.me.lab {
            lock(&l.plan).clone()
        } else {
            if !capture::desktop_open() {
                self.retry = now + 1.0;
                self.phase(Phase::Waiting(say!("O Windows está pedindo permissão ou o PC está bloqueado. A gravação continua sozinha depois.", "Windows is asking for permission or the PC is locked. The recording goes on by itself afterwards.")));
                return Ok(());
            }
            let all = capture::targets();
            let Some(t) = capture::choose(&all, &c.monitor) else {
                self.retry = now + 2.0;
                self.phase(Phase::Waiting(say!("Nenhum monitor ligado.", "No monitor is on.")));
                return Ok(());
            };
            self.gdi |= t.card.is_none();
            self.on.clone_from(&t.key);
            let (fps, lines) = lighter(c.fps, c.lines, self.slow);
            let p = capture::plan(t, self.dup, self.gdi, fps, lines, c.quality);
            lock(&self.me.s).how = Some(How { label: p.way.label(), on_card: p.way.on_card(), whole: p.way.card, slow: self.slow > 0, less: (fps, lines) != (c.fps, c.lines), gdi: self.gdi, hdr: t.hdr, size: p.out(), fps });
            p
        };
        self.rate = plan.rate();
        let run = Run::start(self.next, plan, self.dir, self.clock.zero(), self.tx.clone())?;
        self.run = Some((run, c.video()));
        (self.next, self.got, self.pictures, self.began, self.quit) = (self.next + 1, 0, 0, self.clock.now(), None);
        Ok(())
    }
    fn event(&mut self, e: Event) -> R<()> {
        let now = self.clock.now();
        match e {
            Event::Piece(id, name, start, end) => {
                let Some((run, _)) = self.run.as_ref().filter(|r| r.0.id == id) else { return Ok(()) };
                let file = self.dir.join(name);
                let start = if self.got == 0 { first(&file, end).unwrap_or(start) } else { start };
                let source = match run.plan.source.clone() {
                    #[cfg(test)]
                    Source::Drawn { .. } => Source::Gdi([0; 4]),
                    // the way of Windows changes nothing in the video
                    Source::Card { card, out, .. } => Source::Card { card, out, dup: false },
                    s => s,
                };
                let sig: Sig = (source, run.plan.way.clone(), run.plan.out(), run.plan.fps);
                if self.sig.as_ref().is_some_and(|s| *s != sig) || self.all > 0 && start - self.seen() > ring::HOLE {
                    self.part += 1;
                }
                self.sig = Some(sig);
                (self.got, self.all, self.last) = (self.got + 1, self.all + 1, now);
                if end <= start {
                    return Ok(());
                }
                let p = Piece { bytes: file.metadata().map_or(0, |m| m.len()), file, start, end, part: self.part, hevc: run.plan.way.hevc() };
                if let Some(t) = &mut self.rec && p.end > t.from + 0.02 && t.until.is_none_or(|u| p.start < u) {
                    let f = File::open(&p.file)?;
                    t.queue.push_back((p.clone(), f));
                }
                self.stuck(now);
                self.ring.push(p);
                self.phase(Phase::On);
            }
            Event::Ended(id, words) => {
                let Some((_run, _)) = self.run.take_if(|r| r.0.id == id) else { return Ok(()) };
                let asked = self.quit.take().is_some();
                if asked {
                    self.retry = 0.0;
                    return Ok(());
                }
                self.phase(Phase::Starting);
                if self.me.lab.is_none() && !capture::desktop_open() {
                    self.retry = 0.0; // and the next try says why it waits
                    return Ok(());
                }
                let slow = words == slow().1;
                // one time may be a game that was opening; two together are a PC that never will
                if slow {
                    self.slow = if now - self.began < AGAIN { self.slow + 1 } else { self.slow.max(1) };
                }
                self.fails = if self.got > 0 && (slow || now - self.began > 10.0) { 1 } else { self.fails + 1 };
                // a game going in or out of full screen takes the screen away for some seconds, and may keep it while it is there
                let full = self.full();
                let old = if full { 4 } else { 2 };
                if self.all == 0 && self.fails >= old + 3 || self.all > 0 && self.fails >= 8 && !full {
                    return Err(capture::why(&words));
                }
                if self.fails >= 8 {
                    self.phase(Phase::Waiting(say!("O jogo em tela cheia não está deixando gravar. A gravação continua sozinha depois; em janela sem bordas ela não para.", "The game in full screen is not letting the screen be recorded. The recording goes on by itself afterwards; in a borderless window it does not stop.")));
                }
                // it never worked: the old way of Windows
                self.gdi |= self.fails >= old && self.all == 0;
                self.retry = now + 0.3 * f64::from(self.fails.min(8) - 1);
            }
        }
        Ok(())
    }
    fn full(&self) -> bool {
        self.me.lab.as_ref().map_or_else(|| sys::in_use().full_screen, |l| l.full)
    }
    /// When a game changes to full screen, Windows may go on giving the last picture for ever, without an error. Grabbing again
    /// brings the new ones, in the other way of Windows. In a menu the picture really is still: each time in vain waits twice as long.
    fn stuck(&mut self, now: f64) {
        let Some(all) = self.run.as_ref().and_then(|r| r.0.pictures()) else { return };
        if now - self.glance < 0.5 {
            return; // pieces that come together say nothing about how long there was no picture
        }
        let new = all - std::mem::replace(&mut self.pictures, all);
        self.glance = now;
        if new > 3 || !self.full() {
            (self.still, self.patience) = (0, STILL);
            return;
        }
        self.still += 1;
        if self.still >= self.patience && self.quit.is_none() && let Some((r, _)) = &mut self.run {
            r.quit();
            self.dup = !self.dup;
            (self.quit, self.still, self.patience) = (Some(now), 0, (self.patience * 2).min(60));
        }
    }
    /// Until when there are pictures.
    fn seen(&self) -> f64 {
        self.ring.pieces.back().map_or(0.0, |p| p.end).max(self.rec.as_ref().map_or(0.0, |t| t.end))
    }

    /// Gives the recording the pieces whose sound was heard.
    fn tape(&mut self) -> R<()> {
        let now = self.clock.now();
        let Some(mut t) = self.rec.take() else { return Ok(()) };
        while t.queue.front().is_some_and(|q| q.0.end + HEARD <= now) {
            let (p, f) = t.queue.pop_front().expect("it has one");
            if t.out.as_ref().is_some_and(|o| o.piece != p.part) {
                self.finish(&mut t);
            }
            if t.out.is_none() {
                let dir = lock(&self.me.s).c.folder.clone();
                std::fs::create_dir_all(&dir)?;
                let (to, part) = files::claim(&dir, &format!("{} {}", t.game, t.at), files::PART)?;
                let joiner = Joiner::start(&part, true, t.tracks.len(), p.hevc).inspect_err(|_| _ = std::fs::remove_file(&part))?;
                t.out = Some(Out { joiner, part, to, heard: sample(p.start), piece: p.part });
                lock(&self.me.s).rec.get_or_insert(Rec { since: Instant::now() - Duration::from_secs_f64((now - p.start).max(0.0)), bytes: 0, ending: false });
            }
            let o = t.out.as_mut().expect("just made");
            let to = sample(p.end);
            o.joiner.feed(f, self.sound(&t.tracks, o.heard, to));
            (o.heard, t.end) = (to, p.end);
            if o.joiner.dead() {
                // `finish` names what there is and says why it ended; the last seconds go on
                self.finish(&mut t);
                let mut s = lock(&self.me.s);
                if t.until.is_none() {
                    s.want = None;
                }
                s.rec = None;
                return Ok(());
            }
        }
        // up to the piece in which stopping was asked
        if t.queue.is_empty() && t.until.is_some_and(|u| t.end >= u || self.run.is_none() || now > u + 6.0) {
            if t.out.is_none() {
                self.me.tell(Err(say!("A gravação parou antes da primeira imagem.", "The recording stopped before the first picture.")));
            }
            self.finish(&mut t);
            lock(&self.me.s).rec = None;
            return Ok(());
        }
        self.rec = Some(t);
        Ok(())
    }
    /// Closes the file on the side, and gives it its name.
    fn finish(&self, t: &mut Tape) {
        let Some(o) = t.out.take() else { return };
        let me = self.me.clone();
        // the game may have come to the front after it began
        let name = format!("{} {}", t.game, t.at);
        let to = if name_of(&o.to).starts_with(&name) { o.to } else { files::vacant(o.to.parent().unwrap_or(&o.to), &name) };
        let (gone, ready) = channel::<()>();
        std::thread::spawn(move || {
            let r = me.work(name_of(&to), false, |id, _| {
                drop(gone);
                let end = o.joiner.finish(Duration::from_secs(if me.closing.load(Relaxed) { 5 } else { 120 }));
                me.whole(id, end, &o.part, &to)
            });
            me.saved(r);
        });
        let _ = ready.recv(); // it is in the list, so closing waits for it
    }

    /// The last seconds, when they were asked for and the piece of that moment is here.
    fn save(&mut self, c: &Config) {
        let now = self.clock.now();
        let Some((name, at)) = lock(&self.me.s).save.clone() else { return };
        let ago = at.elapsed().as_secs_f64();
        let until = now - ago;
        let here = self.ring.pieces.back().is_some_and(|p| p.end >= until && p.end + HEARD <= now);
        if !here && ago < 3.0 {
            return;
        }
        lock(&self.me.s).save = None;
        let l = self.ring.cover(until.max(self.ring.pieces.back().map_or(0.0, |p| p.end.min(until + 1.5))), f64::from(c.seconds));
        if l.is_empty() {
            return self.me.fail(say!("Ainda não há nada guardado: espere alguns segundos.", "Nothing is kept yet: wait a few seconds."));
        }
        let name = format!("{name} {}", chrono::Local::now().format("%Y-%m-%d %H-%M-%S"));
        for l in l {
            self.clip(c, &name, &l);
        }
    }
    /// A video of these pieces.
    fn clip(&self, c: &Config, name: &str, l: &[Piece]) {
        let mut open = vec![];
        for p in l {
            match File::open(&p.file) {
                Ok(f) => open.push(f),
                Err(e) => return self.me.fail(e.into()),
            }
        }
        let (tracks, hevc) = (c.tracks(), l[0].hevc);
        let sound = self.sound(&tracks, sample(l[0].start), sample(l[l.len() - 1].end));
        let (me, dir, name) = (self.me.clone(), c.folder.clone(), name.to_string());
        let (gone, ready) = channel::<()>();
        std::thread::spawn(move || {
            let r = me.work(name.clone(), false, |_, _| {
                drop(gone);
                std::fs::create_dir_all(&dir)?;
                let (to, part) = files::claim(&dir, &name, files::PART)?;
                let r = Joiner::start(&part, false, tracks.len(), hevc).and_then(|j| {
                    let mut sound = Some(sound);
                    for f in open {
                        j.feed(f, sound.take().unwrap_or_default());
                    }
                    j.finish(Duration::from_secs(120))
                });
                if r.is_err() {
                    let _ = std::fs::remove_file(&part);
                }
                r?;
                std::fs::rename(&part, &to)?;
                Ok(to)
            });
            if r.is_ok() {
                me.cue(true);
            }
            me.saved(r);
        });
        let _ = ready.recv();
    }

    fn phase(&self, p: Phase) {
        let mut s = lock(&self.me.s);
        if s.phase != p {
            s.phase = p;
            drop(s);
            (self.me.wake)();
        }
    }
    fn show(&mut self, replay: bool) {
        let kept = if replay { self.ring.seconds() } else { 0.0 };
        let mut s = lock(&self.me.s);
        s.kept = kept;
        s.ears = self.ears.each_ref().map(|e| e.as_ref().map_or(sound::OFF, |e| e.state.load(Relaxed)));
        if let (Some(r), Some(t)) = (&mut s.rec, &self.rec) {
            r.ending = t.until.is_some();
            r.bytes = t.out.as_ref().and_then(|o| o.part.metadata().ok()).map_or(r.bytes, |m| m.len());
        }
    }
    /// Whatever stopped it: what was recorded stays.
    fn leave(&mut self) {
        if let Some(mut t) = self.rec.take() {
            while let (Some((p, f)), Some(o)) = (t.queue.pop_front(), &mut t.out) {
                if p.part == o.piece {
                    let to = sample(p.end);
                    o.joiner.feed(f, self.sound(&t.tracks, o.heard, to));
                    o.heard = to;
                }
            }
            self.finish(&mut t);
        }
        self.run = None;
        // it may still hold its last piece
        while !matches!(self.rx.recv_timeout(Duration::from_millis(600)), Ok(Event::Ended(..)) | Err(_)) {}
    }
}
impl Engine {
    fn saved(&self, r: R<PathBuf>) {
        self.look();
        match r {
            Ok(f) => {
                let m = say!("Salvo: {}", "Saved: {}", name_of(&f));
                if !lock(&self.s).c.cue {
                    self.inform(&m, false);
                }
                self.tell(Ok(m));
            }
            Err(e) => self.fail(e),
        }
    }
}

/// The first picture of a run, read from its piece.
fn first(piece: &Path, near: f64) -> Option<f64> {
    use std::io::Read;
    let mut b = vec![];
    File::open(piece).ok()?.take(188 * 200).read_to_end(&mut b).ok()?;
    ring::first_picture(&b, near)
}
/// The place of a device in the tests: packets of ten milliseconds that come late, and nothing at all in silence.
fn pretend(tone: fn(i64) -> Option<Frame>, clock: Clock, track: Arc<Mutex<Track>>, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let mut at = sample(clock.now()) / 480 * 480;
        while !stop.load(Relaxed) {
            let now = sample(clock.now());
            let mut t = lock(&track);
            while at + 480 + 960 < now {
                let p: Vec<Frame> = (at..at + 480).map_while(tone).collect();
                t.put(at, &p);
                at += 480;
            }
            t.silence_to(now - RATE / 10);
            drop(t);
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::Temp;

    /// A tone in the first tenth of each second, when the drawing is white; silence sends nothing.
    fn beep(n: i64) -> Option<Frame> {
        (n.rem_euclid(RATE) < RATE / 10).then(|| [((n as f64 / RATE as f64 * 1000.0 * std::f64::consts::TAU).sin() * 12_000.0) as i16; 2])
    }
    /// Stops it also when the test fails, before its folder is erased.
    struct End(Arc<Engine>);
    impl Drop for End {
        fn drop(&mut self) {
            self.0.close();
        }
    }
    fn lab(card: bool, seconds: Option<f64>) -> Lab {
        // the card and the encoder that this PC would use, with a drawing in the place of the screen
        let real = card.then(|| capture::targets().into_iter().find(|t| t.primary).map(|t| capture::plan(&t, false, false, 60, 0, 1))).flatten().filter(|p| matches!(p.source, Source::Card { .. }));
        let mut plan = real.unwrap_or_else(|| Plan { source: Source::Gdi([0; 4]), way: capture::software(), w: 640, h: 360, fps: 60, lines: None, quality: 1 });
        plan.source = Source::Drawn { card: match plan.source { Source::Card { card, .. } => Some(card), _ => None }, seconds, still: false };
        (plan.w, plan.h) = (640, 360);
        Lab { plan: Mutex::new(plan), tone: beep, full: false }
    }
    fn wait(what: &str, e: &Engine, seconds: u64, mut f: impl FnMut(&State) -> bool) {
        let t = Instant::now();
        while !f(&lock(&e.s)) {
            if t.elapsed() > Duration::from_secs(seconds) {
                let why = { let s = lock(&e.s); format!("{what}: {:?} {:?} {:?}", s.phase, s.msg, s.how) };
                panic!("{why}"); // the lock is free by now: closing needs it
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn raw(f: &Path, args: &[&str]) -> Vec<u8> {
        let mut c = ff::command().unwrap();
        c.args(["-loglevel", "error", "-nostdin", "-i"]).arg(f).args(args).arg("-");
        let o = ff::run(c, Duration::from_secs(120), &AtomicBool::new(false), |_| {}).unwrap();
        assert!(o.ok, "{}", o.stderr);
        o.stdout
    }
    /// When the picture turns white and when the tone begins, in seconds from the start of the file.
    fn marks(f: &Path) -> (Vec<f64>, Vec<f64>) {
        let v = raw(f, &["-map", "0:v", "-vf", "fps=60,scale=32:18,format=gray", "-f", "rawvideo"]);
        let white: Vec<bool> = v.chunks_exact(32 * 18).map(|p| p.iter().map(|b| u32::from(*b)).sum::<u32>() / (32 * 18) > 225).collect();
        let flash = (1..white.len()).filter(|n| white[*n] && !white[n - 1]).map(|n| n as f64 / 60.0).collect();
        let a = raw(f, &["-map", "0:a:0", "-f", "s16le", "-ar", "48000", "-ac", "1"]);
        let a: Vec<i32> = a.chunks_exact(2).map(|b| i32::from(i16::from_le_bytes([b[0], b[1]])).abs()).collect();
        let (mut last, mut tone) = (-1.0, vec![]);
        for (n, s) in a.iter().enumerate().filter(|s| *s.1 > 3000) {
            let _ = s;
            let at = n as f64 / RATE as f64;
            if at - last > 0.5 && n > 0 && last >= 0.0 || last < 0.0 && at > 0.12 {
                tone.push(at);
            }
            last = at;
        }
        (flash, tone)
    }
    /// Every flash has its tone within 60 ms. `holes`: places where the capture may have come back in the middle of one.
    fn together(f: &Path, least: usize, holes: usize) {
        let (flash, tone) = marks(f);
        let far: Vec<f64> = flash.iter().filter_map(|a| tone.iter().map(|b| b - a).min_by(|x, y| x.abs().total_cmp(&y.abs()))).collect();
        println!("{}: {} flashes, {} tones, tone after flash in ms: {:?}", f.file_name().unwrap().display(), flash.len(), tone.len(), far.iter().map(|d| (d * 1000.0).round()).collect::<Vec<_>>());
        // the first and the last may be cut in half
        assert!(far.len() >= least && far[1..far.len() - 1].iter().filter(|d| d.abs() > 0.06).count() <= holes, "{flash:?} {tone:?}");
    }
    fn clips(e: &Engine) -> Vec<PathBuf> {
        let mut l: Vec<_> = files::list(&lock(&e.s).c.folder.clone()).into_iter().map(|c| c.file).collect();
        l.sort();
        l
    }

    #[test]
    fn a_pc_that_cannot_keep_up_gets_less_to_do() {
        assert_eq!([0, 1, 2, 3, 9].map(|n| lighter(120, 0, n)), [(120, 0), (120, 0), (60, 0), (30, 720), (30, 720)]);
        assert_eq!((lighter(60, 1080, 2), lighter(30, 0, 2), lighter(30, 720, 5)), ((30, 1080), (30, 720), (30, 720)));
    }
    #[test]
    fn settings_from_a_file() {
        let c: Config = serde_json::from_str(r#"{"replay":true,"seconds":7,"fps":60,"lines":5000,"quality":9,"mic":7,"folder":"x","record_key":"A","replay_key":""}"#).unwrap();
        let c = c.sane();
        assert_eq!((c.replay, c.seconds, c.lines, c.quality, c.mic, &*c.record_key, &*c.replay_key), (true, 30, 0, 2, 2, "Ctrl+Shift+F7", ""));
        assert!(c.folder.is_absolute() && !Config::default().replay && Config::default().mic == 0 && !Config::default().watch);
        assert_eq!(Config { sound: true, mic: 1, ..Default::default() }.tracks(), [[true, true]]);
        assert_eq!(Config { sound: false, mic: 2, ..Default::default() }.tracks(), [[false, true]]);
        assert!(Config { sound: false, mic: 0, ..Default::default() }.tracks().is_empty());
    }

    /// The last seconds and a recording at the same time, on the graphics card of this PC when it can, in a folder whose path is
    /// longer than 260 characters, then cut, made smaller and closed.
    #[test]
    fn replay_and_recording_together() {
        let t = Temp::new();
        let folder = (0..5).fold(t.0.clone(), |d, n| d.join(format!("{n}{}", "uma pasta com um nome bem comprido é".repeat(2))));
        assert!(folder.as_os_str().len() > 300);
        let e = Engine::with(Config { replay: true, seconds: 15, mic: 2, folder: folder.clone(), ..Default::default() }, true, t.0.clone(), Some(lab(true, None)), || {});
        let _end = End(e.clone());
        println!("{:?}", lock(&e.lab.as_ref().unwrap().plan).way);
        e.go();
        wait("pieces", &e, 40, |s| s.kept > 5.0);
        e.record();
        wait("recording", &e, 10, |s| s.rec.is_some());
        std::thread::sleep(Duration::from_secs(2));
        e.save();
        wait("clip", &e, 30, |s| s.clips.as_ref().is_some_and(|c| c.len() == 1));
        let clip = clips(&e).remove(0);
        std::thread::sleep(Duration::from_secs(2));
        e.stop();
        wait("recorded", &e, 30, |s| s.clips.as_ref().is_some_and(|c| c.len() == 2));
        assert!(lock(&e.s).phase == Phase::On, "the last seconds go on");
        let recording = clips(&e).into_iter().find(|c| *c != clip).unwrap();
        for (f, least) in [(&clip, 5), (&recording, 3)] {
            let i = ff::look(f, 0.0, 64).unwrap().0;
            assert_eq!((i.width, i.height, i.audio), (640, 360, 2), "{i:?}");
            assert!((f64::from(least)..16.5).contains(&i.seconds), "{i:?}");
            together(f, least as usize, 0);
            let top = std::fs::read(f).unwrap();
            let at = |k: &[u8]| top.windows(4).position(|w| w == k).unwrap();
            assert!(at(b"moov") < at(b"mdat") && !top.windows(4).any(|w| w == b"moof"), "with its index first");
        }
        // on a whole picture nothing is encoded, elsewhere the cut is exact
        let (i, never) = (ff::look(&clip, 0.0, 64).unwrap().0, AtomicBool::new(false));
        let k = trim::keys(&clip);
        assert!(k.len() >= 5 && k[0] == 0.0 && k.windows(2).all(|w| (w[1] - w[0] - 1.0).abs() < 0.2), "{k:?}");
        for (from, copy) in [(k[2], true), (k[1] + 0.4, false)] {
            assert_eq!(trim::whole(from, &k, i.fps), copy);
            let out = t.0.join(format!("cut {copy}.mp4"));
            trim::make(&clip, &out, &i, &Do::Cut { from, to: from + 3.0, copy }, &never, |_| {}).unwrap();
            let c = ff::look(&out, 0.0, 64).unwrap().0;
            assert!((c.seconds - 3.0).abs() < 0.08 && c.audio == 2, "{copy}: {c:?}");
            together(&out, 2, 0);
            let (a, b) = (marks(&clip).0, marks(&out).0);
            assert!(b.iter().all(|b| a.iter().any(|a| (a - from - b).abs() < 0.04)), "{copy}: the cut begins where it was asked: {a:?} {from} {b:?}");
        }
        let out = t.0.join("small.mp4");
        trim::make(&clip, &out, &i, &Do::Fit { from: 0.0, to: i.seconds, bytes: trim::DISCORD }, &never, |_| {}).unwrap();
        assert!(out.metadata().unwrap().len() as f64 <= trim::DISCORD);
        assert_eq!(ff::look(&out, 0.0, 64).unwrap().0.audio, 1, "a chat plays one track");
        let s = trim::strip(&clip, i.seconds, 12, 40, 30).unwrap();
        assert_eq!(s.dimensions(), (480, 30));
        let at = Instant::now();
        e.close();
        assert!(!lock(&e.s).session && at.elapsed().as_secs() < 8);
        assert!(!std::fs::read_dir(&t.0).unwrap().flatten().any(|d| d.file_name().to_string_lossy().starts_with("DarkHub-clips-")), "the pieces are gone");
    }

    /// The capture dies every three seconds: one file, in sync, smaller than the screen; and closing in the middle keeps it.
    #[test]
    fn it_goes_on_when_the_capture_dies() {
        let t = Temp::new();
        let mut small = lab(false, Some(3.0));
        small.plan.get_mut().unwrap().lines = Some(180);
        let e = Engine::with(Config { lines: 180, folder: t.0.join("v"), ..Default::default() }, false, t.0.clone(), Some(small), || {});
        let _end = End(e.clone());
        assert!(!lock(&e.s).session, "nothing is on by itself");
        e.save();
        assert!(matches!(&lock(&e.s).msg, Some((_, Err(m))) if m.1.contains("Last seconds")));
        e.record();
        wait("recording", &e, 30, |s| s.rec.as_ref().is_some_and(|r| r.since.elapsed().as_secs() >= 9));
        e.stop();
        wait("recorded", &e, 60, |s| s.clips.as_ref().is_some_and(|c| c.len() == 1) && !s.session);
        let f = clips(&e).remove(0);
        let i = ff::look(&f, 0.0, 64).unwrap().0;
        assert!((i.width, i.height) == (320, 180) && i.seconds > 8.0, "{i:?}");
        together(&f, 4, 3);
        e.record();
        wait("again", &e, 30, |s| s.rec.as_ref().is_some_and(|r| r.since.elapsed().as_secs() >= 2 && r.bytes > 0));
        e.close();
        let l = clips(&e);
        assert_eq!(l.len(), 2, "{:?}", lock(&e.s).msg);
        assert!(l.iter().all(|f| ff::look(f, 0.0, 64).unwrap().0.seconds > 1.5));
        assert!(files::left(&t.0.join("v"), files::PART).is_empty());
    }
    /// A picture that stopped while a game takes the whole screen is grabbed again, and the clip is still one video. Without the
    /// game a still screen is left alone, and so is a game that moves.
    #[test]
    fn a_frozen_game_is_grabbed_again() {
        let one = |full: bool, frozen: bool| {
            let t = Temp::new();
            let mut l = lab(full, None);
            let plan = l.plan.get_mut().unwrap();
            let Source::Drawn { still, .. } = &mut plan.source else { unreachable!() };
            (*still, l.full) = (frozen, full);
            if full && frozen {
                if matches!(plan.source, Source::Drawn { card: None, .. }) {
                    return; // only a card tells
                }
                // of a large picture that stands still an encoder makes tens of thousands of bytes a second
                (plan.w, plan.h) = (2560, 1440);
            }
            let e = Engine::with(Config { replay: true, seconds: 15, folder: t.0.join("v"), ..Default::default() }, false, t.0.clone(), Some(l), || {});
            let _end = End(e.clone());
            e.go();
            wait("pieces", &e, 40, |s| s.kept > 9.0);
            // `r2-000001.ts` is of the second time that it was grabbed
            let again = std::fs::read_dir(&t.0).unwrap().flatten().filter_map(|d| std::fs::read_dir(d.path()).ok()).flatten().flatten().any(|f| f.file_name().to_string_lossy().starts_with("r2-"));
            assert_eq!(again, full && frozen, "full {full}, frozen {frozen}");
            e.save();
            wait("clip", &e, 30, |s| s.clips.as_ref().is_some_and(|c| c.len() == 1));
            assert!(ff::look(&clips(&e)[0], 0.0, 64).unwrap().0.seconds > 8.0);
            assert!(lock(&e.s).phase == Phase::On);
        };
        std::thread::scope(|s| [(true, true), (false, true), (true, false)].map(|(full, frozen)| s.spawn(move || one(full, frozen))).map(|h| h.join().unwrap()));
    }
    /// Asked for and then DarkHub closes, or the last seconds are turned off: the clip is made all the same.
    #[test]
    fn a_clip_asked_for_is_made_before_the_end() {
        let one = |closes: bool| {
            let t = Temp::new();
            let e = Engine::with(Config { replay: true, seconds: 15, folder: t.0.join("v"), ..Default::default() }, false, t.0.clone(), Some(lab(false, None)), || {});
            let _end = End(e.clone());
            e.go();
            wait("pieces", &e, 40, |s| s.kept > 3.0);
            e.save();
            if closes {
                e.close();
            } else {
                let c = Config { replay: false, ..lock(&e.s).c.clone() };
                e.set(c);
                wait("the end", &e, 20, |s| !s.session && s.doing.is_empty());
            }
            let l = clips(&e);
            assert!(l.len() == 1 && ff::look(&l[0], 0.0, 64).unwrap().0.seconds > 3.0, "closes {closes}: {l:?} {:?}", lock(&e.s).msg);
        };
        std::thread::scope(|s| [true, false].map(|c| s.spawn(move || one(c))).map(|h| h.join().unwrap()));
    }
    /// Something good happens, the person leaves the game and the screen has another size: both parts are saved.
    #[test]
    fn the_game_before_the_screen_changed_is_saved_too() {
        let t = Temp::new();
        let e = Engine::with(Config { replay: true, seconds: 15, folder: t.0.join("v"), ..Default::default() }, false, t.0.clone(), Some(lab(false, Some(4.0))), || {});
        let _end = End(e.clone());
        e.go();
        wait("the game", &e, 40, |s| s.kept > 3.0);
        lock(&e.lab.as_ref().unwrap().plan).w = 480;
        wait("the desktop", &e, 20, |s| s.kept > 0.0 && s.kept < 2.5);
        e.save();
        wait("clips", &e, 30, |s| s.clips.as_ref().is_some_and(|c| c.len() == 2));
        let mut l: Vec<_> = clips(&e).iter().map(|f| ff::look(f, 0.0, 64).unwrap().0).collect();
        l.sort_by_key(|i| i.width);
        assert!((l[0].width, l[1].width) == (480, 640) && l[1].seconds > 3.0, "{l:?}");
        together(&clips(&e).into_iter().find(|f| ff::look(f, 0.0, 64).unwrap().0.width == 640).unwrap(), 3, 0);
    }
    /// The drive of the clips was taken out: the recording cannot be, and says so; the last seconds go on.
    #[test]
    fn a_folder_that_is_gone_only_stops_the_recording() {
        let t = Temp::new();
        std::fs::write(t.0.join("file"), "x").unwrap();
        let e = Engine::with(Config { replay: true, seconds: 15, folder: t.0.join("file").join("v"), ..Default::default() }, false, t.0.clone(), Some(lab(false, None)), || {});
        let _end = End(e.clone());
        e.go();
        wait("pieces", &e, 40, |s| s.kept > 2.0);
        e.record();
        wait("why", &e, 10, |s| matches!(&s.msg, Some((_, Err(m))) if m.1.contains("could not be created")));
        std::thread::sleep(Duration::from_millis(300));
        assert!({ let s = lock(&e.s); s.c.replay && s.session && !s.recording() && s.kept > 2.0 });
        let c = Config { folder: t.0.join("v"), ..lock(&e.s).c.clone() };
        e.set(c);
        e.save();
        wait("clip", &e, 30, |s| s.clips.as_ref().is_some_and(|c| c.len() == 1));
    }
    /// Stopped and at once begun again, while the first file still ends: two recordings.
    #[test]
    fn stopped_and_begun_again() {
        let t = Temp::new();
        let e = Engine::with(Config { replay: true, seconds: 15, folder: t.0.join("v"), ..Default::default() }, false, t.0.clone(), Some(lab(false, None)), || {});
        let _end = End(e.clone());
        e.record();
        wait("recording", &e, 30, |s| s.rec.as_ref().is_some_and(|r| r.since.elapsed().as_secs() >= 2));
        e.stop();
        std::thread::sleep(Duration::from_millis(100));
        assert!(lock(&e.s).rec.is_some(), "its last piece is still coming");
        e.record();
        std::thread::sleep(Duration::from_secs(4));
        e.stop();
        wait("recorded", &e, 30, |s| s.clips.as_ref().is_some_and(|c| c.len() == 2) && !s.recording());
        assert!(clips(&e).iter().all(|f| ff::look(f, 0.0, 64).unwrap().0.seconds > 1.5));
    }
    /// What a power cut leaves is a video at the next start.
    #[test]
    fn a_crash_loses_little() {
        let t = Temp::new();
        let v = t.0.join("v");
        let e = Engine::with(Config { folder: v.clone(), ..Default::default() }, false, t.0.clone(), Some(lab(false, None)), || {});
        let _end = End(e.clone());
        e.record();
        wait("recording", &e, 30, |s| s.rec.as_ref().is_some_and(|r| r.since.elapsed().as_secs() >= 5 && r.bytes > 50_000));
        let part = std::fs::read_dir(&v).unwrap().flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|x| x == files::PART)).unwrap();
        let mut b = std::fs::read(&part).unwrap();
        b.truncate(b.len() - 1000);
        // its ffmpeg died and DarkHub did not: the video is there at once, and the message says both things
        let died = t.0.join("died");
        std::fs::create_dir(&died).unwrap();
        std::fs::write(died.join("b.mp4.part"), &b).unwrap();
        std::fs::write(died.join("c.mp4.part"), [7; 5000]).unwrap();
        let why = || say!("O disco encheu.", "The disk is full.");
        let m = e.whole(0, Err(why()), &died.join("b.mp4.part"), &died.join("b.mp4")).unwrap_err();
        assert!(m.1.contains("The disk is full.") && m.1.ends_with("saved: b"), "{m:?}");
        assert!(ff::look(&died.join("b.mp4"), 0.0, 64).unwrap().0.seconds > 2.0 && !died.join("b.mp4.part").exists());
        assert_eq!(e.whole(0, Err(why()), &died.join("c.mp4.part"), &died.join("c.mp4")), Err(why()), "nothing in it: only why");
        let moof = b.windows(4).position(|w| w == b"moof").unwrap();
        std::fs::write(died.join("d.mp4.part"), &b[..moof - 4]).unwrap();
        assert_eq!(e.whole(0, Err(why()), &died.join("d.mp4.part"), &died.join("d.mp4")), Err(why()), "not one picture");
        let at = t.0.join("after");
        std::fs::create_dir(&at).unwrap();
        std::fs::write(at.join("Game 1.2.mp4.part"), b).unwrap();
        std::fs::write(at.join("junk.mp4.part"), [7; 5000]).unwrap();
        std::fs::write(at.join("x.mp4.half"), "x").unwrap();
        e.close();
        let e = Engine::with(Config { folder: at.clone(), ..Default::default() }, false, t.0.clone(), Some(lab(false, None)), || {});
        let _end = End(e.clone());
        e.recover();
        assert_eq!(std::fs::read_dir(&at).unwrap().count(), 1);
        let i = ff::look(&at.join("Game 1.2.mp4"), 0.0, 64).unwrap().0;
        assert!(i.seconds > 2.0 && i.audio == 1, "{i:?}");
    }

    /// The real thing: the screen of the VM, its sound, and the old way of Windows.
    #[test]
    #[ignore = "records the screen: only in the VM"]
    fn vm_records_the_screen() {
        sys::only_in_vm();
        for mic in [0, 1] {
            let t = Temp::new();
            let e = Engine::with(Config { replay: true, seconds: 15, mic, cue: false, folder: t.0.join("v"), ..Default::default() }, false, t.0.clone(), None, || {});
            let _end = End(e.clone());
            e.go();
            wait("pieces", &e, 90, |s| s.kept > 5.0);
            let (how, ears) = { let s = lock(&e.s); (s.how.clone(), s.ears) };
            println!("{how:?} ears {ears:?}");
            e.record();
            std::thread::sleep(Duration::from_secs(6));
            e.save();
            e.stop();
            wait("files", &e, 60, |s| s.clips.as_ref().is_some_and(|c| c.len() == 2));
            for f in clips(&e) {
                let (i, p) = ff::look(&f, 1.0, 320).unwrap();
                println!("{} {i:?}", f.display());
                assert!(i.seconds > 3.0 && i.audio == 1 && i.width > 600);
                let p = p.unwrap();
                assert!(p.pixels().any(|x| x != p.get_pixel(0, 0)), "it is not one colour");
            }
            e.close();
        }
    }
    /// Each monitor of a real PC, without sound, about 15 s each. Only with the yes of who is in front of it (DH_SCREEN_YES: the name of the monitor), and the
    /// videos are erased at the end. Nothing of the picture is shown or kept: only its numbers.
    #[test]
    #[ignore = "records the screen: only with a yes"]
    fn every_monitor_of_this_pc() {
        let yes = std::env::var("DH_SCREEN_YES").expect("nobody said yes");
        for m in capture::targets().into_iter().filter(|m| m.name.contains(&yes)) {
            let t = Temp::new();
            let e = Engine::with(Config { replay: true, seconds: 15, monitor: m.key.clone(), sound: false, cue: false, folder: t.0.join("v"), ..Default::default() }, false, t.0.clone(), None, || {});
            let _end = End(e.clone());
            let at = Instant::now();
            e.go();
            wait("pieces", &e, 30, |s| s.kept > 3.0);
            println!("{} {:?} {} Hz: {:?}, 3 s kept after {:.1} s", m.name, m.size(), m.hz, lock(&e.s).how, at.elapsed().as_secs_f64());
            e.record();
            std::thread::sleep(Duration::from_secs(8));
            e.save();
            e.stop();
            wait("files", &e, 30, |s| s.clips.as_ref().is_some_and(|c| c.len() == 2));
            for f in clips(&e) {
                let (i, p) = ff::look(&f, 1.0, 320).unwrap();
                let mut c = ff::command().unwrap();
                c.args(["-nostdin", "-loglevel", "error", "-i"]).arg(&f).args(["-f", "null", "-"]);
                let o = ff::run(c, Duration::from_secs(60), &AtomicBool::new(false), |_| {}).unwrap();
                println!("{i:?} {:.1} Mbit/s, whole: {} {:?}", f.metadata().unwrap().len() as f64 * 8e-6 / i.seconds, o.ok, o.stderr);
                assert!(o.ok && o.stderr.trim().is_empty() && i.seconds > 5.0 && (i.width, i.height) == m.size() && (i.fps - 60.0).abs() < 1.0);
                let p = p.unwrap();
                assert!(p.pixels().any(|x| x != p.get_pixel(0, 0)), "it is not one colour");
            }
            e.close();
        }
    }
    #[test]
    #[ignore = "records the screen: only in the VM"]
    fn vm_the_old_way_of_windows() {
        sys::only_in_vm();
        let t = Temp::new();
        let all = capture::targets();
        let p = capture::plan(capture::choose(&all, "").unwrap(), false, true, 30, 720, 0);
        println!("{p:?}");
        let e = Engine::with(Config { folder: t.0.join("v"), ..Default::default() }, false, t.0.clone(), Some(Lab { plan: Mutex::new(p), tone: beep, full: false }), || {});
        let _end = End(e.clone());
        e.record();
        wait("recording", &e, 60, |s| s.rec.as_ref().is_some_and(|r| r.since.elapsed().as_secs() >= 5));
        e.stop();
        wait("file", &e, 60, |s| s.clips.as_ref().is_some_and(|c| c.len() == 1));
        assert!(ff::look(&clips(&e)[0], 0.0, 64).unwrap().0.seconds > 4.0);
    }
}
