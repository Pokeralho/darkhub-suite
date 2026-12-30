//! The window: tabs, places, the folder as a list or as pictures, and a look at what is chosen. Whatever may wait for a disk
//! is done elsewhere and arrives as `News`.
use crate::disk::{self, By, Drive, Entry, Kind, Order, View};
use crate::pack::{self, Fail, Job, To, Work};
use crate::shell::{self, Back, Do, Done, Guests, Thumbs};
use crate::view::Show;
use dh_core::i18n::I18n;
use dh_core::{motion, settings};
use eframe::egui::{self, ColorImage, Pos2, TextureHandle};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// How folders are shown, and the ones that the person wanted in another way.
    pub all: Order,
    pub own: HashMap<PathBuf, Order>,
    /// All of them as `all`, also the ones that begin in another way (`App::order_of`).
    pub same: bool,
    /// Hidden files are always in sight, so that nothing bad hides there; out of it only until the window closes.
    #[serde(skip)]
    pub hide: bool,
    pub preview: bool,
    /// Folders kept at the side.
    pub pins: Vec<PathBuf>,
    /// Folders opened lately, the last one first.
    pub recent: Vec<PathBuf>,
    pub window: Option<[i32; 4]>,
    pub maximized: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self { all: Order::default(), own: HashMap::new(), same: false, hide: false, preview: true, pins: vec![], recent: vec![], window: None, maximized: false }
    }
}

pub enum News {
    Read { tab: u64, seq: u64, got: Result<Vec<Entry>, String>, print: u64, branch: Option<String> },
    Found { tab: u64, seq: u64, list: Vec<Entry>, end: bool },
    Done(Done, Did),
    Drives(Vec<Drive>),
    Thumb(PathBuf, i32, Option<ColorImage>),
    Text(PathBuf, Option<String>),
    Weight(PathBuf, (u64, u64, u64)),
    /// Another copy was asked to open these.
    Call(Vec<String>),
    Code(PathBuf),
    /// An archive that asks for its password. True: the one that was given is wrong.
    Locked(Work, bool),
}
/// What to say when it ends.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Did {
    Quiet,
    Binned(usize),
    /// Made now: its name comes next.
    Made,
    Undone,
    Unpacked,
    Packed,
    /// What went wrong with an archive.
    Broken,
    Empty,
    Letters,
    /// Without 7-Zip there are no passwords.
    NoWord,
}
/// To the window, from any thread.
#[derive(Clone)]
pub struct Post(Sender<News>, egui::Context);
impl Post {
    pub fn send(&self, n: News) {
        if self.0.send(n).is_ok() {
            self.1.request_repaint();
        }
    }
    pub fn wake(&self) {
        self.1.request_repaint();
    }
}

#[derive(Default)]
pub struct Tab {
    pub id: u64,
    /// None: the first page.
    pub dir: Option<PathBuf>,
    pub order: Order,
    pub back: Vec<Option<PathBuf>>,
    pub next: Vec<Option<PathBuf>>,
    pub items: Vec<Entry>,
    /// Of the search in the folders inside; `Some` while its answers are what is shown.
    pub hits: Option<Vec<Entry>>,
    /// What passes, by its place in the list.
    pub shown: Vec<usize>,
    /// Where each group begins in `shown`, when they are in groups.
    pub parts: Vec<(u8, usize)>,
    /// Both by their place in `shown`.
    pub cursor: Option<usize>,
    pub anchor: usize,
    pub find: String,
    pub error: Option<String>,
    pub loading: bool,
    pub looking: Option<Arc<AtomicBool>>,
    pub branch: Option<String>,
    pub print: u64,
    /// To choose once they are there.
    pub want: Vec<PathBuf>,
    /// The cursor has to come into view.
    pub follow: bool,
    pub seq: u64,
    /// Where the list was, and where it has to go.
    pub scroll: f32,
    pub scroll_to: Option<f32>,
}
impl Tab {
    pub fn list(&self) -> &Vec<Entry> {
        self.hits.as_ref().unwrap_or(&self.items)
    }
    pub fn list_mut(&mut self) -> &mut Vec<Entry> {
        self.hits.as_mut().unwrap_or(&mut self.items)
    }
    /// In another order, with the cursor on the same file.
    fn reorder(&mut self) {
        let order = self.order;
        let was = self.cursor.and_then(|c| self.at(c)).map(|e| e.path.clone());
        self.cursor = None;
        disk::sort(self.list_mut(), order);
        self.sift();
        self.cursor = was.and_then(|p| (0..self.shown.len()).find(|n| self.at(*n).is_some_and(|e| e.path == p)));
        self.anchor = self.cursor.unwrap_or(0);
    }
    pub fn at(&self, n: usize) -> Option<&Entry> {
        self.list().get(*self.shown.get(n)?)
    }
    pub fn chosen(&self) -> impl Iterator<Item = &Entry> {
        self.shown.iter().filter_map(|n| self.list().get(*n)).filter(|e| e.on)
    }
    pub fn paths(&self) -> Vec<PathBuf> {
        self.chosen().map(|e| e.path.clone()).collect()
    }
    /// After the list or what was typed changed. What no longer shows is no longer chosen: nobody deletes what they do not see.
    pub fn sift(&mut self) {
        let words: Vec<String> = if self.hits.is_some() { vec![] } else { disk::plain(&self.find).split_whitespace().map(Into::into).collect() };
        let cursor = self.cursor.and_then(|c| self.at(c)).map(|e| e.path.clone());
        let mut shown = vec![];
        for (n, e) in self.list_mut().iter_mut().enumerate() {
            let name = if words.is_empty() { String::new() } else { disk::plain(&e.name) };
            if words.iter().all(|w| name.contains(w.as_str())) { shown.push(n) } else { e.on = false }
        }
        self.parts = disk::parts(self.list(), &shown, self.order);
        self.shown = shown;
        self.cursor = cursor.and_then(|c| (0..self.shown.len()).find(|n| self.at(*n).is_some_and(|e| e.path == c)));
        self.anchor = self.cursor.unwrap_or(0);
    }
    pub fn choose(&mut self, n: usize) {
        self.none();
        self.toggle(n);
    }
    pub fn none(&mut self) {
        self.list_mut().iter_mut().for_each(|e| e.on = false);
    }
    pub fn toggle(&mut self, n: usize) {
        if let Some(i) = self.shown.get(n).copied() {
            let e = &mut self.list_mut()[i];
            e.on = !e.on;
            (self.cursor, self.anchor) = (Some(n), n);
        }
    }
    /// From where it began to here.
    pub fn range(&mut self, n: usize) {
        self.none();
        for k in self.anchor.min(n)..=self.anchor.max(n) {
            if let Some(i) = self.shown.get(k).copied() {
                self.list_mut()[i].on = true;
            }
        }
        self.cursor = Some(n);
    }
    pub fn all(&mut self) {
        for k in 0..self.shown.len() {
            let i = self.shown[k];
            self.list_mut()[i].on = true;
        }
    }
    pub fn name(&self, t: &I18n) -> String {
        match &self.dir {
            None => t.tx("Início", "Home").into(),
            Some(d) => named(d),
        }
    }
}
/// `D:\` has no name of its own.
pub fn named(d: &Path) -> String {
    d.file_name().map_or_else(|| d.display().to_string().trim_end_matches('\\').into(), |n| n.to_string_lossy().into_owned())
}

/// What the person asked for while the window was drawn, done once nothing is borrowed.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Go(PathBuf),
    Home,
    Back,
    Next,
    Up,
    Reload,
    /// The chosen ones, or a folder in another tab.
    Open,
    Tab(Option<PathBuf>),
    Pick(usize),
    Close(usize),
    Copy,
    Cut,
    Paste,
    PasteIn(PathBuf),
    Bin,
    Delete,
    Rename,
    Folder,
    File,
    Undo,
    Props,
    With,
    More,
    Terminal,
    Code,
    Path,
    Pin(PathBuf),
    Unpin(PathBuf),
    All,
    Sort(By),
    Down(bool),
    Group(Option<By>),
    View(View),
    /// Every folder like this one.
    Same,
    Unpack(To),
    /// Asks where to.
    UnpackTo,
    /// The end of the new one, and whether it has a password.
    Pack(&'static str, bool),
    /// The work with archives, given up.
    Stop,
    Hidden,
    Preview,
    Address,
    Find,
    Deep,
    Drop(Vec<PathBuf>, PathBuf, bool),
    Windows,
    Trash,
}

/// The one folder that is looked at again and again, by a thread of its own. No handle is kept on it: a disk can be taken out.
#[derive(Default)]
struct Watch {
    tab: u64,
    dir: Option<PathBuf>,
    hidden: bool,
    seq: u64,
    print: u64,
    order: Order,
}
/// The password of an archive, being written.
pub struct Word {
    pub what: Work,
    pub text: String,
    pub wrong: bool,
    pub first: bool,
}

pub struct Rename {
    pub path: PathBuf,
    pub text: String,
    pub first: bool,
}
#[derive(Default)]
pub struct Look {
    pub path: Option<PathBuf>,
    pub text: Option<String>,
    pub weight: Option<(u64, u64, u64)>,
    stop: Option<Arc<AtomicBool>>,
}

pub struct App {
    pub t: I18n,
    pub prefs: Prefs,
    pub tabs: Vec<Tab>,
    pub now: usize,
    ids: u64,
    news: Receiver<News>,
    pub post: Post,
    pub window: isize,
    pub guests: Guests,
    pub thumbs: Thumbs,
    /// `None` inside: being made, or there is none.
    pub pics: HashMap<(PathBuf, i32), Option<TextureHandle>>,
    pub drives: Vec<Drive>,
    pub places: Vec<(&'static str, PathBuf)>,
    undo: Vec<Vec<Back>>,
    pub busy: usize,
    pub toast: Option<(String, bool, f64)>,
    pub cut: Option<(HashSet<PathBuf>, u32)>,
    /// Asked before they are deleted for good.
    pub doomed: Option<Vec<PathBuf>>,
    pub rename: Option<Rename>,
    pub word: Option<Word>,
    /// The ones that wait for that one to be answered.
    pub words: Vec<Word>,
    /// Archives being made or opened, and what they are called.
    pub jobs: Vec<(Arc<Job>, String)>,
    outs: Vec<PathBuf>,
    to: dh_core::ui::Ask<PathBuf>,
    pub address: Option<String>,
    pub to_find: bool,
    watch: Arc<Mutex<Watch>>,
    seen: Arc<AtomicBool>,
    pub look: Look,
    /// Files taken by the mouse, still inside the window.
    pub drag: Option<Vec<PathBuf>>,
    pub band: Option<Pos2>,
    pub typed: (String, f64),
    /// The mouse button went up outside, and nobody told the window.
    lifted: bool,
    paste: bool,
    /// This Ctrl+V already counted; and the V that came as a letter.
    pasted: bool,
    letter: bool,
    /// The mouse left the window with files.
    pub out: bool,
    held: bool,
    /// Where files can be let go, as they were last drawn.
    pub drops: Vec<(egui::Rect, PathBuf)>,
    pub over: Option<PathBuf>,
    pub code: Option<PathBuf>,
    pub shot: Option<crate::Shot>,
    drives_read: f64,
    /// Closed while Windows still works for it.
    leaving: bool,
    pub show: Show,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shot: Option<crate::Shot>, open: Vec<String>) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let window = cc.window_handle().ok().and_then(|h| match h.as_raw() {
            RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
            _ => None,
        }).unwrap_or(0);
        let mut a = Self::with(&cc.egui_ctx, window);
        if shot.is_none() {
            motion::set(&cc.egui_ctx, motion::of_windows());
            if window != 0 && a.prefs.window.is_some_and(|w| dh_core::window::put(window, w)) {
                if a.prefs.maximized {
                    cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                }
            } else {
                dh_core::window::fit(&cc.egui_ctx);
            }
            dh_core::window::first_picture(&cc.egui_ctx, window);
            let ctx = cc.egui_ctx.clone();
            shell::receive(window, a.guests.clone(), move || ctx.request_repaint());
            let post = a.post.clone();
            crate::one::listen(window, move |l| post.send(News::Call(l)));
            a.keep_looking();
        }
        a.shot = shot;
        a.call(open);
        a
    }
    /// Without a window (tests): `window` 0.
    pub fn with(ctx: &egui::Context, window: isize) -> Self {
        egui_extras::install_image_loaders(ctx);
        dh_core::theme::install(ctx);
        let (tx, news) = channel();
        let post = Post(tx, ctx.clone());
        let p = post.clone();
        let thumbs = Thumbs::new(move |path, side, i| p.send(News::Thumb(path, side, i)));
        dh_core::sys::set_window(window);
        let p = post.clone();
        std::thread::spawn(move || {
            p.send(News::Drives(disk::drives()));
            if let Some(c) = code() {
                p.send(News::Code(c));
            }
        });
        let t = I18n::new(settings::lang());
        dh_core::ui::set_words(ctx, &t);
        Self {
            t, prefs: if cfg!(test) { Default::default() } else { settings::load("files") }, tabs: vec![Tab { id: 1, ..Default::default() }], now: 0, ids: 1, news, post, window, guests: Default::default(), thumbs, pics: HashMap::new(), drives: vec![], places: disk::places(), undo: vec![], busy: 0, toast: None, cut: None, doomed: None, rename: None, word: None, words: vec![], jobs: vec![], outs: vec![], to: Default::default(), address: None, to_find: false, watch: Default::default(), seen: Arc::new(AtomicBool::new(true)), look: Look::default(), drag: None, band: None, typed: Default::default(), lifted: false, paste: false, pasted: false, letter: false, out: false, held: false, drops: vec![], over: None, code: None, shot: None, drives_read: 0.0, leaving: false, show: Show::default(),
        }
    }
    pub fn tab(&mut self) -> &mut Tab {
        let n = self.now.min(self.tabs.len() - 1);
        &mut self.tabs[n]
    }
    pub fn here(&self) -> &Tab {
        &self.tabs[self.now.min(self.tabs.len() - 1)]
    }

    /// Folders, or files to show in theirs, each in a tab.
    fn call(&mut self, l: Vec<String>) {
        for s in l {
            // as the one of Windows: the folder, with this chosen in it
            let only = s.strip_prefix("/select,");
            let Some(p) = disk::place(only.unwrap_or(&s), None) else {
                if s.trim().len() > 6 {
                    shell::windows_shows(&s); // `shell:RecycleBinFolder` and others that are not on a disk
                }
                continue;
            };
            let file = p.is_file() || only.is_some() && p.exists() && p.parent().is_some();
            let dir = if file { p.parent().map(Path::to_path_buf) } else { Some(p.clone()) };
            // the one that is there already
            if let Some(n) = self.tabs.iter().position(|t| t.dir.is_some() && t.dir == dir) {
                self.now = n;
            } else {
                if self.here().dir.is_some() {
                    self.new_tab();
                }
                self.go(dir);
            }
            if file {
                self.tab().want = vec![p];
                self.load();
            }
        }
    }
    fn new_tab(&mut self) {
        self.ids += 1;
        let n = (self.now + 1).min(self.tabs.len());
        self.tabs.insert(n, Tab { id: self.ids, ..Default::default() });
        self.now = n;
    }

    pub fn go(&mut self, to: Option<PathBuf>) {
        let t = self.tab();
        if t.dir != to {
            let was = t.dir.take();
            t.back.push(was);
            t.next.clear();
            t.dir = to;
        }
        self.arrive();
    }
    fn arrive(&mut self) {
        for (p, s) in self.thumbs.forget() {
            self.pics.remove(&(p, s));
        }
        if self.pics.len() > 500 {
            self.pics.clear();
        }
        (self.rename, self.address, self.band) = (None, None, None);
        let t = self.tab();
        if let Some(s) = t.looking.take() {
            s.store(true, Relaxed);
        }
        t.items.clear();
        t.shown.clear();
        t.find.clear();
        (t.hits, t.cursor, t.anchor, t.error, t.branch, t.scroll_to) = (None, None, 0, None, None, Some(0.0));
        let d = t.dir.clone();
        if let Some(d) = d {
            self.prefs.recent.retain(|r| *r != d);
            self.prefs.recent.insert(0, d);
            self.prefs.recent.truncate(12);
            self.save();
        }
        self.load();
    }
    /// Reads the folder of this tab again.
    pub fn load(&mut self) {
        let (hidden, post) = (!self.prefs.hide, self.post.clone());
        let order = self.here().dir.as_ref().map(|d| self.order_of(d));
        let t = self.tab();
        t.order = order.unwrap_or(t.order);
        let order = t.order;
        t.seq += 1;
        let (tab, seq) = (t.id, t.seq);
        let Some(d) = t.dir.clone() else {
            t.loading = false;
            return self.look_drives();
        };
        t.loading = true;
        std::thread::spawn(move || {
            let mut got = disk::read(&d, hidden);
            let print = got.as_ref().map_or(0, |l| disk::print(l));
            if let Ok(l) = &mut got {
                disk::sort(l, order);
            }
            post.send(News::Read { tab, seq, got: got.map_err(|e| e.to_string()), print, branch: disk::branch(&d) });
        });
    }
    pub fn look_drives(&mut self) {
        let post = self.post.clone();
        std::thread::spawn(move || post.send(News::Drives(disk::drives())));
    }
    /// The folder on the screen, once a second while somebody can see it.
    fn keep_looking(&self) {
        let (w, seen, post) = (Arc::downgrade(&self.watch), self.seen.clone(), self.post.clone());
        std::thread::spawn(move || {
            let mut slow = 0;
            loop {
                std::thread::sleep(Duration::from_millis(1000));
                let Some(w) = w.upgrade() else { return };
                let (tab, dir, hidden, seq, print, order) = {
                    let w = w.lock().unwrap_or_else(|e| e.into_inner());
                    (w.tab, w.dir.clone(), w.hidden, w.seq, w.print, w.order)
                };
                slow = if slow > 0 { slow - 1 } else { 0 };
                let Some(d) = dir.filter(|_| seen.load(Relaxed) && slow == 0) else { continue };
                let from = std::time::Instant::now();
                let Ok(mut l) = disk::read(&d, hidden) else { continue };
                // a large folder or a slow disk is not asked all the time
                slow = (from.elapsed().as_millis() / 10).min(30) as u32;
                let now = disk::print(&l);
                if now != print {
                    disk::sort(&mut l, order);
                    post.send(News::Read { tab, seq, got: Ok(l), print: now, branch: disk::branch(&d) });
                }
            }
        });
    }
    /// Looks in the folders inside too.
    fn deep(&mut self) {
        let (hidden, post) = (!self.prefs.hide, self.post.clone());
        let t = self.tab();
        let Some(d) = t.dir.clone().filter(|_| !t.find.trim().is_empty()) else { return };
        if let Some(s) = t.looking.take() {
            s.store(true, Relaxed);
        }
        t.none();
        t.seq += 1;
        let (tab, seq, words, stop) = (t.id, t.seq, t.find.clone(), Arc::new(AtomicBool::new(false)));
        (t.looking, t.hits, t.loading, t.scroll_to) = (Some(stop.clone()), Some(vec![]), false, Some(0.0));
        t.sift();
        std::thread::spawn(move || {
            disk::search(&d, &words, hidden, &stop, |list| post.send(News::Found { tab, seq, list, end: false }));
            post.send(News::Found { tab, seq, list: vec![], end: true });
        });
    }
    /// What was typed changed.
    pub fn sifted(&mut self) {
        let t = self.tab();
        if let Some(s) = t.looking.take() {
            s.store(true, Relaxed);
        }
        if t.hits.take().is_some() {
            t.seq += 1;
        }
        t.sift();
        t.scroll_to = Some(0.0);
    }

    pub fn work(&mut self, what: Do, did: Did) {
        let (post, over) = (self.post.clone(), self.window);
        self.busy += 1;
        std::thread::spawn(move || post.send(News::Done(shell::work(what, over, over == 0), did)));
    }
    pub fn news(&mut self, ctx: &egui::Context) {
        while let Ok(n) = self.news.try_recv() {
            match n {
                News::Read { tab, seq, got, print, branch } => {
                    let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.seq == seq) else { continue };
                    (t.loading, t.branch, t.print) = (false, branch, print);
                    match got {
                        Err(e) => {
                            t.items.clear();
                            t.error = Some(e);
                        }
                        Ok(l) => {
                            // the same ones stay chosen
                            let on: HashSet<PathBuf> = t.items.iter().filter(|e| e.on).map(|e| e.path.clone()).collect();
                            let old: HashMap<PathBuf, u64> = t.items.iter().filter(|e| e.kind.pictured()).map(|e| (e.path.clone(), e.time)).collect();
                            t.error = None;
                            t.items = l;
                            // it may have been read before the person changed the order
                            disk::sort(&mut t.items, t.order);
                            for e in &mut t.items {
                                e.on = on.contains(&e.path);
                                if old.get(&e.path).is_some_and(|o| *o != e.time) {
                                    self.pics.retain(|k, _| k.0 != e.path);
                                }
                            }
                        }
                    }
                    let want = std::mem::take(&mut t.want);
                    if want.is_empty() {
                        t.sift();
                    } else if t.hits.is_none() {
                        t.none();
                        t.find.clear();
                        t.sift();
                        for n in 0..t.shown.len() {
                            if t.at(n).is_some_and(|e| want.contains(&e.path)) {
                                t.toggle(n);
                                t.follow = true;
                            }
                        }
                    }
                }
                News::Found { tab, seq, list, end } => {
                    let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.seq == seq) else { continue };
                    if let Some(h) = &mut t.hits && !list.is_empty() {
                        h.extend(list);
                        t.reorder();
                    }
                    if end {
                        t.looking = None;
                    }
                    t.sift();
                }
                News::Done(d, did) => self.done(d, did, ctx),
                News::Drives(d) => self.drives = d,
                News::Thumb(p, side, i) => {
                    // forgotten while it was being made: not needed any more
                    if let Some(x) = self.pics.get_mut(&(p.clone(), side)) {
                        *x = i.map(|i| ctx.load_texture(p.to_string_lossy(), i, egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear))));
                    }
                }
                News::Text(p, s) => if self.look.path.as_ref() == Some(&p) {
                    self.look.text = s;
                },
                News::Weight(p, w) => if self.look.path.as_ref() == Some(&p) {
                    self.look.weight = Some(w);
                },
                News::Call(l) => {
                    self.leaving = false;
                    self.call(l);
                }
                News::Code(c) => self.code = Some(c),
                News::Locked(w, wrong) => if !self.leaving { self.ask_word(w, wrong) },
            }
        }
    }
    fn done(&mut self, d: Done, did: Did, ctx: &egui::Context) {
        self.busy = self.busy.saturating_sub(1);
        let until = ctx.input(|i| i.time) + 6.0;
        if !d.back.is_empty() {
            self.undo.push(d.back.clone());
            if self.undo.len() > 40 {
                self.undo.remove(0);
            }
        }
        if let Some(e) = d.error {
            self.toast = Some((e, false, until + 4.0));
        } else if let (Did::Binned(n), false) = (did, d.back.is_empty()) {
            self.toast = Some((if n == 1 { self.t.tx("1 item na Lixeira", "1 item in the Recycle Bin").into() } else { format!("{n} {}", self.t.tx("itens na Lixeira", "items in the Recycle Bin")) }, true, until));
        } else if did == Did::Undone {
            self.toast = Some((self.t.tx("Desfeito", "Undone").into(), false, until - 3.0));
        } else if matches!(did, Did::Unpacked | Did::Packed) && !d.new.is_empty() {
            let one = d.new.first().filter(|_| d.new.len() == 1).map(|p| format!(": {}", named(p))).unwrap_or_default();
            self.toast = Some((format!("{}{one}", if did == Did::Packed { self.t.tx("Compactado", "Compressed") } else { self.t.tx("Extraído", "Extracted") }), !d.back.is_empty(), until));
        } else if did == Did::Broken {
            self.toast = Some((self.t.tx("Este arquivo está danificado ou não é um compactado", "This file is damaged or is not an archive").into(), false, until + 2.0));
        } else if did == Did::NoWord {
            self.toast = Some((self.t.tx("Falta o 7-Zip do DarkHub para usar senha. Instale o DarkHub de novo.", "The 7-Zip of DarkHub, needed for a password, is missing. Install DarkHub again.").into(), false, until + 2.0));
        } else if did == Did::Letters {
            self.toast = Some((self.t.tx("A senha de um ZIP não aceita acentos. O 7z aceita.", "The password of a ZIP takes only plain letters. A 7z takes any.").into(), false, until + 2.0));
        } else if did == Did::Empty {
            self.toast = Some((self.t.tx("Não há nada dentro deste compactado", "There is nothing in this archive").into(), false, until));
        }
        if did == Did::Made && let Some(p) = d.new.first() {
            self.rename = Some(Rename { path: p.clone(), text: named(p), first: true });
        }
        if self.here().dir.is_some() {
            let here = self.here().dir.clone();
            let new: Vec<PathBuf> = d.new.into_iter().filter(|p| p.parent().map(Path::to_path_buf) == here).collect();
            if !new.is_empty() {
                self.tab().want = new;
            }
            if self.here().hits.is_some() { self.deep() } else { self.load() }
        }
        self.look_drives();
    }

    pub fn act(&mut self, a: Act, ctx: &egui::Context) {
        match a {
            Act::Go(p) => self.go(Some(p)),
            Act::Home => self.go(None),
            Act::Back | Act::Next => {
                let t = self.tab();
                let (from, to) = if a == Act::Back { (&mut t.back, &mut t.next) } else { (&mut t.next, &mut t.back) };
                if let Some(d) = from.pop() {
                    let was = std::mem::replace(&mut t.dir, d);
                    to.push(was.clone());
                    self.arrive();
                    // coming out of a folder, it is the one that is chosen
                    self.tab().want.extend(was);
                }
            }
            Act::Up => if let Some(d) = self.here().dir.clone() {
                self.go(d.parent().map(Path::to_path_buf));
                self.tab().want = vec![d];
            },
            Act::Reload => {
                self.pics.clear();
                self.load();
                self.look_drives();
            }
            Act::Open => {
                let (dirs, files): (Vec<_>, Vec<_>) = self.here().chosen().map(|e| (e.dir, e.path.clone())).partition(|e| e.0);
                if !files.is_empty() {
                    shell::open(files.into_iter().map(|f| f.1).collect());
                }
                let mut dirs = dirs.into_iter().take(12).map(|d| d.1);
                if let Some(d) = dirs.next() {
                    let rest: Vec<PathBuf> = dirs.collect();
                    self.go(Some(d));
                    let now = self.now;
                    for d in rest {
                        self.new_tab();
                        self.go(Some(d));
                    }
                    self.now = now;
                }
            }
            Act::Tab(d) => {
                self.new_tab();
                self.arrive();
                if let Some(d) = d {
                    self.tab().dir = Some(d);
                    self.arrive();
                }
            }
            Act::Pick(n) => {
                self.now = n.min(self.tabs.len() - 1);
                (self.rename, self.address) = (None, None);
                if self.here().hits.is_none() {
                    self.load();
                }
            }
            Act::Close(n) => {
                if self.tabs.len() == 1 {
                    return ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if n < self.tabs.len() {
                    if let Some(s) = self.tabs.remove(n).looking {
                        s.store(true, Relaxed);
                    }
                    if self.now > n || self.now == self.tabs.len() {
                        self.now -= 1;
                    }
                    if self.here().hits.is_none() {
                        self.load();
                    }
                }
            }
            Act::Copy | Act::Cut => {
                let l = self.here().paths();
                if !l.is_empty() {
                    let n = shell::copy(self.window, &l, a == Act::Cut);
                    self.cut = n.filter(|_| a == Act::Cut).map(|n| (l.into_iter().collect(), n));
                }
            }
            Act::Paste => if let Some(d) = self.here().dir.clone() {
                self.act(Act::PasteIn(d), ctx);
            },
            Act::PasteIn(d) => if let Some((l, cut)) = shell::paste(self.window) {
                if cut {
                    shell::clear(self.window);
                    self.cut = None;
                }
                self.work(if cut { Do::Move(l, d) } else { Do::Copy(l, d) }, Did::Quiet);
            },
            Act::Bin => {
                let l = self.here().paths();
                if !l.is_empty() {
                    let n = l.len();
                    self.work(Do::Bin(l), Did::Binned(n));
                }
            }
            Act::Delete => {
                let l = self.here().paths();
                self.doomed = (!l.is_empty()).then_some(l);
            }
            Act::Rename => {
                let one = {
                    let mut l = self.here().chosen();
                    l.next().filter(|_| l.next().is_none()).map(|e| Rename { path: e.path.clone(), text: e.name.clone(), first: true })
                };
                self.rename = one.or(self.rename.take());
            }
            Act::Folder | Act::File => if let Some(d) = self.here().dir.clone() {
                let folder = a == Act::Folder;
                let base = if folder { self.t.tx("Nova pasta", "New folder") } else { self.t.tx("Novo arquivo", "New file") };
                let name = |n: usize| format!("{base}{}{}", if n > 1 { format!(" {n}") } else { String::new() }, if folder { "" } else { ".txt" });
                let name = (1..).map(name).find(|n| !d.join(n).exists()).unwrap_or_default();
                self.work(if folder { Do::Folder(d, name) } else { Do::File(d, name) }, Did::Made);
            },
            Act::Undo => {
                self.toast = None;
                if let Some(b) = self.undo.pop() {
                    self.work(Do::Undo(b), Did::Undone);
                }
            }
            Act::Props => {
                let l = self.here().paths();
                let l = if l.is_empty() { self.here().dir.clone().into_iter().collect() } else { l };
                if !l.is_empty() {
                    shell::properties(l);
                }
            }
            Act::With => if let Some(e) = self.here().chosen().find(|e| !e.dir) {
                shell::open_with(e.path.clone());
            },
            Act::More => {
                let l = self.here().paths();
                let l = if l.is_empty() { self.here().dir.clone().into_iter().collect() } else { l };
                if !l.is_empty() {
                    shell::menu(l, || {}); // what it changes, the watcher sees
                }
            }
            Act::Terminal => if let Some(d) = self.folder() {
                let wt = dh_core::sys::on_path("wt.exe");
                let s = d.display().to_string();
                // a `\` before the quote would be read as part of it
                let args = if wt.is_some() { format!("-d \"{}\"", s.replace('\\', "/")) } else { String::new() };
                shell::start(wt.unwrap_or_else(|| "powershell.exe".into()), args, d);
            },
            Act::Code => if let (Some(d), Some(c)) = (self.here().chosen().next().map(|e| e.path.clone()).or_else(|| self.here().dir.clone()), self.code.clone()) {
                let s = d.display().to_string();
                shell::start(c, format!("\"{}{}\"", s, if s.ends_with('\\') { "\\" } else { "" }), self.here().dir.clone().unwrap_or(d));
            },
            Act::Path => {
                let l = self.here().paths();
                let l = if l.is_empty() { self.here().dir.clone().into_iter().collect() } else { l };
                ctx.copy_text(l.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n"));
            }
            Act::Pin(p) => if !self.prefs.pins.contains(&p) {
                self.prefs.pins.push(p);
                self.save();
            },
            Act::Unpin(p) => {
                self.prefs.pins.retain(|x| *x != p);
                self.save();
            }
            Act::All => self.tab().all(),
            Act::Sort(by) => {
                // a new column starts by what is looked for in it: the last ones, the largest ones
                let o = self.here().order;
                self.order(Order { by, down: if o.by == by { !o.down } else { matches!(by, By::Time | By::Size) }, ..o });
            }
            Act::Down(down) => self.order(Order { down, ..self.here().order }),
            Act::Group(group) => self.order(Order { group, ..self.here().order }),
            Act::View(view) => self.order(Order { view, ..self.here().order }),
            Act::Same => {
                (self.prefs.all, self.prefs.same) = (self.here().order, true);
                self.prefs.own.clear();
                self.toast = Some((self.t.tx("Todas as pastas ficam como esta", "Every folder looks like this one").into(), false, ctx.input(|i| i.time) + 3.0));
                self.save();
            }
            Act::Unpack(to) => {
                let l = self.archives();
                self.pack(l.into_iter().map(|p| Work::Out(p, to.clone())).collect(), None);
            }
            Act::UnpackTo => {
                self.outs = self.archives();
                let dir = self.here().dir.clone();
                if !self.outs.is_empty() {
                    self.to.open(ctx, move |d| if let Some(p) = dir { d.set_directory(p) } else { d }.pick_folder());
                }
            }
            Act::Pack(end, word) => {
                let l = self.here().paths();
                if let Some(out) = pack::new_one(&l, end) {
                    let w = Work::In(l, out);
                    if word { self.ask_word(w, false) } else { self.pack(vec![w], None) }
                }
            }
            Act::Stop => self.jobs.iter().for_each(|j| j.0.stop.store(true, Relaxed)),
            Act::Hidden => {
                self.prefs.hide = !self.prefs.hide;
                self.load();
            }
            Act::Preview => {
                self.prefs.preview = !self.prefs.preview;
                self.save();
            }
            Act::Address => self.address = Some(self.here().dir.as_ref().map_or(String::new(), |d| d.display().to_string())),
            Act::Find => self.to_find = self.here().dir.is_some(),
            Act::Deep => self.deep(),
            Act::Drop(l, to, cut) => {
                // into itself, or where it already is
                let l: Vec<PathBuf> = l.into_iter().filter(|p| !to.starts_with(p) && !(cut && p.parent() == Some(&to))).collect();
                if !l.is_empty() {
                    self.work(if cut { Do::Move(l, to) } else { Do::Copy(l, to) }, Did::Quiet);
                }
            }
            Act::Windows => {
                let d = self.here().dir.as_ref().map_or_else(|| "shell:MyComputerFolder".into(), |d| d.display().to_string());
                shell::windows_shows(&d);
            }
            Act::Trash => shell::windows_shows("shell:RecycleBinFolder"),
        }
    }
    /// As the person left it. The ones of Windows begin as Windows has them: what came last on top, and pictures large.
    fn order_of(&self, d: &Path) -> Order {
        if let Some(o) = self.prefs.own.get(d) {
            return *o;
        }
        let place = self.places.iter().find(|p| p.1 == d && !self.prefs.same).map(|p| p.0);
        match place {
            Some("Download") => Order { by: By::Time, down: true, group: Some(By::Time), ..self.prefs.all },
            Some("Image" | "Film") => Order { view: View::Large, ..self.prefs.all },
            _ => self.prefs.all,
        }
    }
    /// This folder in another way, now and the next times.
    fn order(&mut self, o: Order) {
        let t = self.tab();
        let was = std::mem::replace(&mut t.order, o);
        if (was.by, was.down, was.group) != (o.by, o.down, o.group) {
            t.reorder();
        }
        t.follow = t.cursor.is_some();
        if let Some(d) = self.here().dir.clone() {
            self.prefs.own.remove(&d);
            if self.order_of(&d) != o {
                if self.prefs.own.len() >= 300 && let Some(k) = self.prefs.own.keys().next().cloned() {
                    self.prefs.own.remove(&k);
                }
                self.prefs.own.insert(d, o);
            }
        }
        self.save();
    }
    fn archives(&self) -> Vec<PathBuf> {
        self.here().chosen().filter(|e| !e.dir && pack::opens(&e.name)).map(|e| e.path.clone()).collect()
    }
    pub fn ask_word(&mut self, what: Work, wrong: bool) {
        let w = Word { what, text: String::new(), wrong, first: true };
        if self.word.is_some() { self.words.insert(0, w) } else { self.word = Some(w) }
    }
    /// One after the other. What asks for a password asks at its turn, and the others go on.
    pub fn pack(&mut self, l: Vec<Work>, word: Option<String>) {
        let Some(first) = l.first() else { return };
        let (name, did) = match first {
            Work::Out(p, _) => (format!("{} {}", self.t.tx("Extraindo", "Extracting"), if l.len() == 1 { named(p) } else { format!("{} {}", l.len(), self.t.tx("arquivos", "files")) }), Did::Unpacked),
            Work::In(_, p) => (format!("{} {}", self.t.tx("Compactando", "Compressing"), named(p)), Did::Packed),
        };
        let (job, post, over) = (Arc::new(Job::default()), self.post.clone(), self.window);
        self.jobs.push((job.clone(), name));
        self.busy += 1;
        std::thread::spawn(move || {
            let (mut all, mut end, many) = (Done::default(), did, l.len() as u32);
            for (n, w) in l.into_iter().enumerate() {
                let tell = |p: u32| {
                    job.part.store((n as u32 * 100 + p) / many, Relaxed);
                    post.wake();
                };
                tell(0);
                match pack::work(&w, word.as_deref(), &job, over, &tell) {
                    Ok(d) => {
                        all.new.extend(d.new);
                        all.back.extend(d.back);
                        all.error = d.error.or(all.error);
                    }
                    Err(Fail::Stopped) => break,
                    Err(Fail::Locked) => post.send(News::Locked(w, word.is_some())),
                    Err(Fail::Broken) => end = Did::Broken,
                    Err(Fail::Empty) => end = Did::Empty,
                    Err(Fail::Letters) => end = Did::Letters,
                    Err(Fail::NoWord) => end = Did::NoWord,
                    Err(Fail::Say(s)) => all.error = Some(s),
                }
            }
            drop(job); // the window knows by this that it ended
            post.send(News::Done(all, end));
        });
    }
    /// The one folder that is chosen, or the one on the screen.
    fn folder(&self) -> Option<PathBuf> {
        self.here().chosen().find(|e| e.dir).map(|e| e.path.clone()).or_else(|| self.here().dir.clone())
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    fn save(&self) {
        if self.shot.is_none() && !cfg!(test) {
            settings::save_later("files", &self.prefs);
        }
    }
    /// The name was written.
    pub fn renamed(&mut self, r: Rename) {
        let name = r.text.trim().trim_end_matches('.');
        if name.is_empty() || name == named(&r.path) {
            return;
        }
        if name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
            self.toast = Some((format!("{} \\ / : * ? \" < > |", self.t.tx("Um nome não pode ter", "A name cannot have")), false, self.post.1.input(|i| i.time) + 5.0));
            return;
        }
        self.work(Do::Rename(r.path, name.into()), Did::Quiet);
    }
    /// A picture of it, asked the first time.
    pub fn pic(&mut self, p: &Path, side: i32, icon: bool) -> Option<TextureHandle> {
        let k = (p.to_path_buf(), side);
        if let Some(t) = self.pics.get(&k) {
            return t.clone();
        }
        self.thumbs.ask(k.0.clone(), side, icon);
        self.pics.insert(k, None);
        None
    }
    /// What the panel at the right shows follows what is chosen.
    fn look(&mut self) {
        let one = {
            let mut l = self.here().chosen();
            match (l.next(), l.next()) {
                (Some(e), None) => Some((e.path.clone(), e.dir, e.kind, e.away)),
                _ => None,
            }
        };
        if self.look.path.as_ref() == one.as_ref().map(|o| &o.0) {
            return;
        }
        if let Some(s) = self.look.stop.take() {
            s.store(true, Relaxed);
        }
        self.look = Look { path: one.as_ref().map(|o| o.0.clone()), ..Default::default() };
        let Some((p, dir, kind, away)) = one.filter(|o| self.prefs.preview && !o.3) else { return };
        let post = self.post.clone();
        if dir {
            let stop = Arc::new(AtomicBool::new(false));
            self.look.stop = Some(stop.clone());
            std::thread::spawn(move || {
                // who goes through a list with the arrows does not have each one weighed
                std::thread::sleep(Duration::from_millis(250));
                if let Some(w) = disk::weigh(&p, &stop) {
                    post.send(News::Weight(p, w));
                }
            });
        } else if matches!(kind, Kind::Text | Kind::Code | Kind::Other) && !away {
            std::thread::spawn(move || {
                let s = disk::text(&p);
                post.send(News::Text(p, s));
            });
        }
    }
}

/// Visual Studio Code, where its installers put it.
fn code() -> Option<PathBuf> {
    let at = |v: &str, rest: &str| std::env::var_os(v).map(|d| PathBuf::from(d).join(rest)).filter(|p| p.is_file());
    at("LOCALAPPDATA", r"Programs\Microsoft VS Code\Code.exe").or_else(|| at("ProgramFiles", r"Microsoft VS Code\Code.exe"))
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        // the modal loop of a drag kept the button that went up
        if std::mem::take(&mut self.lifted) {
            raw.events.push(egui::Event::PointerButton { pos: egui::pos2(-1.0, -1.0), button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
            raw.events.push(egui::Event::PointerGone);
        }
        self.hear(raw);
    }
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.news(ctx);
        // a copy still going on ends before the program does, without the window
        if self.busy > 0 && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.leaving = true;
            shell::hide(self.window);
        } else if self.leaving && self.busy == 0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.seen.store(ctx.input(|i| i.viewport().visible()) != Some(false), Relaxed);
        let t = self.here();
        *self.watch.lock().unwrap_or_else(|e| e.into_inner()) = Watch { tab: t.id, dir: t.dir.clone().filter(|_| !t.loading && t.hits.is_none() && t.error.is_none() && self.rename.is_none()), hidden: !self.prefs.hide, seq: t.seq, print: t.print, order: t.order };
    }
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.frame(ui);
        let ctx = ui.ctx().clone();
        crate::take_shot(self, &ctx);
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.shot.is_none() {
            if let Some((r, max)) = dh_core::window::place(self.window) {
                (self.prefs.window, self.prefs.maximized) = (Some(r), max);
            }
            let _ = settings::save("files", &self.prefs);
            settings::flush();
        }
    }
}
impl App {
    fn hear(&mut self, raw: &egui::RawInput) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL};
        // Ctrl+V only says something when there is a text in the clipboard, and here there are files
        let down = raw.focused && unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) < 0 && GetAsyncKeyState(i32::from(b'V')) < 0 };
        self.paste |= down && !self.held || raw.events.iter().any(|e| matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_)) && !self.held);
        self.pasted |= self.paste;
        // too quick to be seen held: its beginning was kept from us, and its end was not
        for e in &raw.events {
            if let egui::Event::Key { key: egui::Key::V, pressed, modifiers, .. } = e {
                self.paste |= !pressed && modifiers.command && !std::mem::take(&mut self.pasted) && !self.letter;
                self.letter = *pressed;
            }
        }
        self.held = down;
    }
    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let paste = std::mem::take(&mut self.paste);
        // coming back to the window: a disk may have come or gone
        let time = ctx.input(|i| i.time);
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) && time - self.drives_read > 3.0 {
            self.drives_read = time;
            self.look_drives();
        }
        if self.cut.as_ref().is_some_and(|c| c.1 != shell::clip_number()) {
            self.cut = None;
        }
        self.jobs.retain(|j| Arc::strong_count(&j.0) > 1);
        if let Some(d) = self.to.poll() {
            let l = std::mem::take(&mut self.outs).into_iter().map(|p| Work::Out(p, To::At(d.clone()))).collect();
            self.pack(l, None);
        }
        self.look();
        let mut acts = self.keys(&ctx, paste);
        self.draw(ui, &mut acts);
        self.dragging(ui, &mut acts);
        for a in acts {
            self.act(a, &ctx);
        }
    }
    /// The files left the window: from here Windows carries them. It returns when they are let go.
    pub fn carry(&mut self, l: &[PathBuf]) {
        (self.drag, self.out) = (None, false);
        shell::drag(self.window, l);
        self.lifted = true;
        self.post.1.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::tests::Temp;
    use egui::{Event, Key, Modifiers, PointerButton, vec2};
    use egui_kittest::{Harness, kittest::Queryable};

    fn open(t: &Temp) -> Harness<'static, Option<App>> {
        let dir = t.0.display().to_string();
        let mut h = Harness::builder().with_size(vec2(1100.0, 700.0)).with_step_dt(1.0 / 60.0).build_ui_state(move |ui, a: &mut Option<App>| {
            let a = a.get_or_insert_with(|| {
                let mut a = App::with(ui.ctx(), 0);
                motion::set(ui.ctx(), motion::Level::Off);
                a.prefs = Prefs::default();
                a.call(vec![dir.clone()]);
                a
            });
            a.news(&ui.ctx().clone());
            a.frame(ui);
        }, None);
        settle(&mut h, |a| !a.here().loading && !a.here().items.is_empty());
        h
    }
    fn app<'a>(h: &'a Harness<'static, Option<App>>) -> &'a App {
        h.state().as_ref().unwrap()
    }
    /// Windows and the disk answer in their time.
    fn settle(h: &mut Harness<'static, Option<App>>, done: impl Fn(&App) -> bool) {
        for _ in 0..400 {
            h.step();
            if h.state().as_ref().is_some_and(&done) {
                h.step();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("it never came: {:?}", app(h).here().items.iter().map(|e| &e.name).collect::<Vec<_>>());
    }
    fn chosen(h: &Harness<'static, Option<App>>) -> Vec<String> {
        app(h).here().chosen().map(|e| e.name.clone()).collect()
    }
    fn at(h: &Harness<'static, Option<App>>, name: &str) -> Pos2 {
        h.query_all_by_label(name).map(|n| n.rect()).find(|r| r.left() > 200.0 && r.top() > 90.0).unwrap().center()
    }
    fn press(h: &mut Harness<'static, Option<App>>, p: Pos2, m: Modifiers) {
        h.event(Event::ModifiersChanged(m));
        h.event(Event::PointerMoved(p));
        h.step();
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: m });
            h.step();
        }
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.step();
    }

    #[test]
    fn the_mouse_and_the_arrows_choose() {
        let t = Temp::new("choose").with(&["dir/", "a.txt", "b.txt", "c.txt"]);
        let mut h = open(&t);
        let (a, c) = (at(&h, "a.txt"), at(&h, "c.txt"));
        press(&mut h, a, Modifiers::NONE);
        assert_eq!(chosen(&h), ["a.txt"]);
        press(&mut h, c, Modifiers::CTRL | Modifiers::COMMAND);
        assert_eq!(chosen(&h), ["a.txt", "c.txt"]);
        press(&mut h, a, Modifiers::NONE);
        press(&mut h, c, Modifiers::SHIFT);
        assert_eq!(chosen(&h), ["a.txt", "b.txt", "c.txt"]);
        h.key_press(Key::Home);
        h.step();
        assert_eq!(chosen(&h), ["dir"]);
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
        h.step();
        assert_eq!(chosen(&h), ["dir", "a.txt"]);
        h.event(Event::Text("c".into()));
        h.step();
        assert_eq!(chosen(&h), ["c.txt"]);
        // in another order the cursor stays on its file
        let a = h.state_mut().as_mut().unwrap();
        a.order(Order { down: true, ..Default::default() });
        assert_eq!(a.here().cursor.and_then(|c| a.here().at(c)).map(|e| e.name.as_str()), Some("c.txt"));
        a.order(Order::default());
        // what the search hides is not chosen any more
        h.key_press_modifiers(Modifiers::CTRL, Key::A);
        h.step();
        let a = h.state_mut().as_mut().unwrap();
        a.tab().find = "b".into();
        a.sifted();
        assert_eq!(chosen(&h), ["b.txt"]);
    }
    #[test]
    fn in_and_out_of_folders_and_tabs() {
        let t = Temp::new("walk").with(&["dir/", "dir/in.txt", "z.txt"]);
        let mut h = open(&t);
        let d = at(&h, "dir");
        press(&mut h, d, Modifiers::NONE);
        press(&mut h, d, Modifiers::NONE); // twice at the same place is a double click
        settle(&mut h, |a| a.here().items.iter().any(|e| e.name == "in.txt"));
        h.key_press(Key::Backspace);
        settle(&mut h, |a| a.here().items.iter().any(|e| e.name == "z.txt"));
        assert_eq!(chosen(&h), ["dir"]);
        h.key_press_modifiers(Modifiers::ALT, Key::ArrowRight);
        settle(&mut h, |a| a.here().items.iter().any(|e| e.name == "in.txt"));
        h.key_press_modifiers(Modifiers::CTRL, Key::T);
        h.step();
        assert_eq!((app(&h).tabs.len(), app(&h).here().dir.clone()), (2, None));
        h.key_press_modifiers(Modifiers::CTRL, Key::W);
        settle(&mut h, |a| a.tabs.len() == 1 && a.here().dir.is_some());
        // a folder that is not there says so
        h.state_mut().as_mut().unwrap().go(Some(t.0.join("gone")));
        settle(&mut h, |a| a.here().error.is_some());
    }
    #[test]
    fn a_new_name_a_new_folder_and_back() {
        let t = Temp::new("name").with(&["a.txt", "b.txt"]);
        let mut h = open(&t);
        let a = at(&h, "a.txt");
        press(&mut h, a, Modifiers::NONE);
        h.key_press(Key::F2);
        h.step();
        h.step();
        h.event(Event::Text("novo".into())); // only the name was chosen, not its end
        h.step();
        h.key_press(Key::Enter);
        settle(&mut h, |a| a.busy == 0 && a.here().chosen().any(|e| e.name == "novo.txt"));
        assert!(t.0.join("novo.txt").exists());
        h.key_press_modifiers(Modifiers::CTRL, Key::Z);
        settle(&mut h, |a| a.busy == 0 && a.here().items.iter().any(|e| e.name == "a.txt"));
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::N);
        settle(&mut h, |a| a.rename.is_some() && a.here().items.iter().any(|e| e.dir));
        h.key_press(Key::Escape);
        h.step();
        h.step();
        assert!(app(&h).rename.is_none());
    }
    #[test]
    fn the_menu_has_its_size_and_leaves_with_escape() {
        let t = Temp::new("menu").with(&["a.txt", "b.txt"]);
        let mut h = open(&t);
        let a = at(&h, "a.txt");
        for pressed in [true, false] {
            h.event(Event::PointerMoved(a));
            h.event(Event::PointerButton { pos: a, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            h.step();
        }
        (0..12).for_each(|_| h.step());
        let line = h.get_by_label("Renomear").rect();
        assert!((200.0..300.0).contains(&line.width()), "{line:?}");
        h.key_press(Key::Escape);
        (0..12).for_each(|_| h.step());
        assert!(h.query_by_label("Renomear").is_none());
    }
    fn menu(h: &mut Harness<'static, Option<App>>, p: Pos2) {
        for pressed in [true, false] {
            h.event(Event::PointerMoved(p));
            h.event(Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            h.step();
        }
        (0..12).for_each(|_| h.step());
    }
    #[test]
    fn an_archive_is_made_and_opened_from_the_menu() {
        let t = Temp::new("zipmenu").with(&["a.txt"]);
        let mut h = open(&t);
        let a = at(&h, "a.txt");
        menu(&mut h, a);
        assert!(h.query_by_label("Extrair aqui").is_none());
        let p = h.get_by_label("Compactar").rect().center();
        press(&mut h, p, Modifiers::NONE);
        (0..12).for_each(|_| h.step());
        let p = h.get_by_label("Em ZIP").rect().center();
        press(&mut h, p, Modifiers::NONE);
        settle(&mut h, |a| a.busy == 0 && a.here().chosen().any(|e| e.name == "a.zip"));
        (0..12).for_each(|_| h.step());
        let z = at(&h, "a.zip");
        menu(&mut h, z);
        assert!(["Extrair aqui", "Extrair para…"].iter().all(|l| h.query_by_label(l).is_some()));
        let p = h.get_by_label("Extrair para “a”").rect().center();
        press(&mut h, p, Modifiers::NONE);
        settle(&mut h, |a| a.busy == 0 && a.here().chosen().any(|e| e.name == "a" && e.dir));
        assert!(t.0.join("a/a.txt").is_file() && app(&h).can_undo() && app(&h).jobs.is_empty());
        // the ones with a password ask for it, one at a time
        for s in ["r.7z", "s.7z"] {
            pack::work(&Work::In(vec![t.0.join("a.txt")], t.0.join(s)), Some("abc"), &Job::default(), 0, &|_| {}).unwrap();
        }
        h.state_mut().as_mut().unwrap().pack(["r.7z", "s.7z"].map(|s| Work::Out(t.0.join(s), To::Folder)).into(), None);
        settle(&mut h, |a| a.word.is_some() && a.words.len() == 1);
        h.key_press(Key::Escape);
        (0..3).for_each(|_| h.step());
        assert!(app(&h).word.is_some() && app(&h).words.is_empty() && !t.0.join("r").exists());
        (0..12).for_each(|_| h.step());
        h.event(Event::Text("abc".into()));
        h.step();
        h.key_press(Key::Enter);
        settle(&mut h, |a| a.busy == 0 && a.word.is_none() && t.0.join("s/a.txt").is_file());
    }
    #[test]
    fn each_folder_keeps_its_way_and_groups_are_walked() {
        let t = Temp::new("ways").with(&["sub/", "a.txt", "b.txt", "c.txt", "x.png", "y.png"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        let a = h.state_mut().as_mut().unwrap();
        a.act(Act::View(View::Medium), &ctx);
        a.act(Act::Group(Some(By::Kind)), &ctx);
        assert_eq!(a.here().parts.iter().map(|p| p.1).collect::<Vec<_>>(), [0, 1, 3]);
        h.step();
        for (key, name) in [(Key::Home, "sub"), (Key::ArrowDown, "x.png"), (Key::ArrowRight, "y.png"), (Key::ArrowDown, "b.txt"), (Key::ArrowUp, "y.png"), (Key::ArrowUp, "sub")] {
            h.key_press(key);
            h.step();
            assert_eq!(chosen(&h), [name], "{key:?}");
        }
        let a = h.state_mut().as_mut().unwrap();
        a.go(Some(t.0.join("sub")));
        assert_eq!(a.here().order, Order::default());
        a.act(Act::Back, &ctx);
        assert_eq!((a.here().order.view, a.here().order.group), (View::Medium, Some(By::Kind)));
        a.act(Act::Same, &ctx);
        a.go(Some(t.0.join("sub")));
        assert_eq!((a.here().order.view, a.prefs.own.len()), (View::Medium, 0));
        let d = a.places.iter().find(|p| p.0 == "Download").map(|p| p.1.clone());
        a.prefs = Prefs::default();
        assert!(d.is_none_or(|d| a.order_of(&d).group == Some(By::Time)));
    }
    #[test]
    fn hidden_files_are_in_sight() {
        let t = Temp::new("unseen").with(&["a.txt", "h.exe"]);
        assert!(dh_core::proc::hidden("attrib").args(["+h", "+s"]).arg(t.0.join("h.exe")).status().unwrap().success());
        let mut h = open(&t);
        assert_eq!(app(&h).here().shown.len(), 2);
        h.key_press_modifiers(Modifiers::CTRL, Key::H);
        settle(&mut h, |a| !a.here().loading && a.here().shown.len() == 1);
    }
    /// Ctrl+V pressed and let go between two frames: the window only hears the end of the V.
    #[test]
    fn a_quick_paste_counts_once() {
        let t = Temp::new("paste").with(&["a.txt"]);
        let mut h = open(&t);
        let a = h.state_mut().as_mut().unwrap();
        let v = |pressed, modifiers| egui::Event::Key { key: Key::V, physical_key: None, pressed, repeat: false, modifiers };
        let mut hear = |l: Vec<Event>| {
            a.hear(&egui::RawInput { events: l, focused: false, ..Default::default() });
            std::mem::take(&mut a.paste)
        };
        assert!(hear(vec![v(false, Modifiers::COMMAND)]) && hear(vec![v(false, Modifiers::COMMAND)]), "twice");
        assert!(hear(vec![Event::Paste("x".into())]) && !hear(vec![v(false, Modifiers::COMMAND)]), "only once");
        assert!(!hear(vec![v(true, Modifiers::ALT)]) && !hear(vec![v(false, Modifiers::ALT)]));
        assert!(!hear(vec![v(true, Modifiers::NONE), v(false, Modifiers::COMMAND)]), "a letter");
    }
    #[test]
    fn a_file_is_dragged_into_a_folder() {
        let t = Temp::new("drag").with(&["dir/", "a.txt", "b.txt"]);
        for grid in [false, true] {
            let mut h = open(&t);
            h.state_mut().as_mut().unwrap().tab().order.view = if grid { View::Medium } else { View::Details };
            h.step();
            let name = if grid { "b.txt" } else { "a.txt" };
            let (a, d) = (at(&h, name), at(&h, "dir"));
            h.event(Event::PointerMoved(a));
            h.step();
            h.event(Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
            h.step();
            for k in 1..=5 {
                h.event(Event::PointerMoved(a.lerp(d, k as f32 / 5.0)));
                h.step();
            }
            h.step();
            assert_eq!(app(&h).over, Some(t.0.join("dir")));
            h.event(Event::PointerButton { pos: d, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
            settle(&mut h, |a| a.busy == 0 && a.drag.is_none() && a.here().items.iter().all(|e| e.name != name));
            assert!(t.0.join("dir").join(name).exists());
        }
    }
    #[test]
    fn many_files_cost_only_what_is_seen() {
        let t = Temp::new("many").with(&["a"]);
        let mut h = open(&t);
        let a = h.state_mut().as_mut().unwrap();
        let one = a.here().items[0].clone();
        a.tab().items = (0..100_000).map(|n| Entry { name: format!("file {n}.dat"), path: t.0.join(format!("file {n}.dat")), ..one.clone() }).collect();
        a.tab().sift();
        h.step();
        let from = std::time::Instant::now();
        for _ in 0..30 {
            h.step();
        }
        let one = from.elapsed().as_secs_f64() / 30.0 * 1000.0;
        println!("a frame with 100000 files: {one:.2} ms");
        assert!(one < 40.0, "{one}");
    }
}
