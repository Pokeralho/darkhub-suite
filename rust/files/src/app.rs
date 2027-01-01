//! The window: tabs, places, the folder as a list or as pictures, and a look at what is chosen. Whatever may wait for a disk
//! is done elsewhere and arrives as `News`.
use crate::disk::{self, By, Drive, Entry, Kind, Order, View};
use crate::inner;
use crate::loose;
use crate::pack::{self, Fail, Job, Then, To, Work};
use crate::shell::{self, Back, Do, Done, Guests, Thumbs};
use crate::task::{End, Talk};
use crate::tell::{self, Failed};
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
    /// `order`: the one they come in.
    Read { tab: u64, seq: u64, got: std::io::Result<Vec<Entry>>, order: Order, print: u64, branch: Option<String> },
    /// `end`: it looked at everything, or (true) there was too much.
    Found { tab: u64, seq: u64, list: Vec<Entry>, end: Option<bool> },
    /// What a search had found, as it is now.
    Again { tab: u64, seq: u64, list: Vec<Entry> },
    Done(Done, Did, Was),
    /// The disks of this PC, or (true) the ones of others.
    Drives(bool, Vec<Drive>),
    /// A disk came or went.
    Plugged,
    /// The folder that a shortcut leads to, for this tab.
    Leads(u64, PathBuf),
    Thumb(PathBuf, i32, Option<ColorImage>),
    Text(PathBuf, Option<String>),
    Weight(PathBuf, (u64, u64, u64)),
    /// Another copy was asked to open these.
    Call(Vec<String>),
    Code(PathBuf),
    /// An archive that asks for its password. True: the one that was given is wrong.
    Locked(Work, bool),
    /// What was asked from an archive is on the disk: the places in it, and the files.
    Lent(Vec<PathBuf>, Vec<PathBuf>, Then),
}
/// What was chosen, and written in the search, when something began.
pub type Was = (HashSet<PathBuf>, String);
/// What to say when it ends.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Did {
    Quiet,
    Binned,
    Moved,
    /// Its end, which tells the kind, is another one.
    Ended,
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
    /// The disk has no room.
    Full,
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
    /// It is inside an archive: what is in it can only be looked at, opened and taken out.
    pub packed: bool,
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
    /// The search found too much to show.
    pub more: bool,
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
        self.cursor = was.and_then(|p| self.find_path(&p));
        self.anchor = self.cursor.unwrap_or(0);
    }
    /// Where a file is in what is shown.
    pub fn find_path(&self, p: &Path) -> Option<usize> {
        (0..self.shown.len()).find(|n| self.at(*n).is_some_and(|e| e.path == p))
    }
    /// Another list in the place of the one that is here: the same files stay chosen, and the cursor on its own, or where it
    /// was when that one is gone. `new`: to be chosen instead.
    fn renew(&mut self, l: Vec<Entry>, new: Vec<PathBuf>) {
        let on: HashSet<PathBuf> = self.chosen().map(|e| e.path.clone()).collect();
        let (was, place) = (self.cursor.and_then(|c| self.at(c)).map(|e| e.path.clone()), self.cursor);
        self.cursor = None;
        *self.list_mut() = l;
        self.list_mut().iter_mut().for_each(|e| e.on = on.contains(&e.path));
        self.sift();
        let new: HashSet<PathBuf> = new.into_iter().collect();
        let there: Vec<usize> = if new.is_empty() { vec![] } else { (0..self.shown.len()).filter(|n| self.at(*n).is_some_and(|e| new.contains(&e.path))).collect() };
        if !there.is_empty() {
            self.none();
            there.into_iter().for_each(|n| self.toggle(n));
            self.follow = true;
        } else if let Some(k) = place {
            self.cursor = was.and_then(|p| self.find_path(&p)).or(self.shown.len().checked_sub(1).map(|last| k.min(last)));
            self.anchor = self.cursor.unwrap_or(0);
        }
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
        self.cursor = cursor.and_then(|c| self.find_path(&c));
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
/// What went wrong with an archive, in the words of a person.
fn wrong(t: &I18n, did: Did) -> Option<&str> {
    Some(match did {
        Did::Broken => t.tx("Este arquivo está danificado ou não é um compactado", "This file is damaged or is not an archive"),
        Did::NoWord => t.tx("Falta o 7-Zip do DarkHub para usar senha. Instale o DarkHub de novo.", "The 7-Zip of DarkHub, needed for a password, is missing. Install DarkHub again."),
        Did::Full => t.tx("Parado: o disco ficaria sem espaço", "Stopped: the disk would run out of space"),
        Did::Letters => t.tx("A senha de um ZIP não aceita acentos. O 7z aceita.", "The password of a ZIP takes only plain letters. A 7z takes any."),
        Did::Empty => t.tx("Não há nada dentro deste compactado", "There is nothing in this archive"),
        _ => return None,
    })
}
/// `D:\` has no name of its own.
pub fn named(d: &Path) -> String {
    d.file_name().map_or_else(|| d.display().to_string().trim_end_matches('\\').into(), |n| n.to_string_lossy().into_owned())
}

/// It always ends with the name of the program, which `swap.rs` of the desktop looks for.
fn title(dir: Option<&Path>) -> String {
    let d = dir.map(named).filter(|d| !d.is_empty()).map(|d| d.chars().take(120).collect::<String>() + " - ");
    d.unwrap_or_default() + "DarkHub Files"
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
    /// All but this one.
    Others(usize),
    /// The last tab that was closed.
    Reopen,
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
    /// Of the chosen ones, or of this.
    Props(Option<PathBuf>),
    With,
    Admin,
    /// The menu of Windows.
    More(Option<PathBuf>),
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
    /// What is on no disk yet, let go over this folder.
    Take(loose::Held, PathBuf),
    /// Let go here, and the other program gave nothing: why.
    Unhanded(String),
    Windows,
    Trash,
    /// Windows asks before.
    EmptyTrash,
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
    /// It could not be read: once it can, it is shown again.
    bad: bool,
}
/// Something written or asked by another program, once the disk told what it is.
struct Way {
    path: PathBuf,
    file: bool,
    /// Written in the address: a file is opened. If not, it is shown in its folder, in a tab.
    typed: bool,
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
    /// These get the name, each with its number: the ones that were chosen when it began, whatever is chosen when it ends.
    pub many: Vec<PathBuf>,
}
#[derive(Default)]
pub struct Look {
    pub path: Option<PathBuf>,
    pub text: Option<String>,
    pub weight: Option<(u64, u64, u64)>,
    /// When it was changed, and whether the panel was there: another answer is another look.
    of: (u64, bool),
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
    /// `None` inside: being made, or there is none. With the frame that last needed it.
    pub pics: HashMap<(PathBuf, i32), (Option<TextureHandle>, u64)>,
    pub drives: Vec<Drive>,
    pub places: Vec<(&'static str, PathBuf)>,
    undo: Vec<Vec<Back>>,
    /// The one going back now, and how many more were asked for: one at a time, as each may need the one before.
    undoing: Option<Vec<Back>>,
    undo_next: usize,
    /// What was cut and is being moved, and the number of the clipboard since.
    cutting: Option<(Vec<PathBuf>, u32)>,
    closed: Vec<(usize, Tab)>,
    ways: Vec<Receiver<Vec<Way>>>,
    asking: [Arc<AtomicBool>; 2],
    pub busy: usize,
    pub toast: Option<(String, bool, f64)>,
    pub cut: Option<(HashSet<PathBuf>, u32)>,
    /// What copies, moves and deletes now: how far it is, and what it asks.
    pub tasks: Vec<Arc<Talk>>,
    pub failed: Option<Failed>,
    /// The answer is also for the others.
    pub every: bool,
    /// Asked whether to close in the middle.
    pub leave: bool,
    /// Asked before they are deleted for good.
    pub doomed: Option<Vec<PathBuf>>,
    /// Programs that look like something else: asked before they are opened.
    pub risky: Option<Vec<PathBuf>>,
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
    /// What Windows calls the window: in Alt+Tab, two of them are told apart by it.
    title: String,
    paste: bool,
    /// This Ctrl+V already counted; and the V that came as a letter.
    pasted: bool,
    letter: bool,
    /// The mouse left the window with files.
    pub out: bool,
    /// What last came out of an archive to be carried, and where it is now.
    lent: Option<(Vec<PathBuf>, Vec<PathBuf>)>,
    /// To be carried once nothing is being drawn.
    hand: Option<Vec<PathBuf>>,
    held: bool,
    /// Where files can be let go, as they were last drawn.
    pub drops: Vec<(egui::Rect, PathBuf)>,
    pub over: Option<PathBuf>,
    pub code: Option<PathBuf>,
    pub shot: Option<crate::Shot>,
    /// Closed while Windows still works for it.
    pub leaving: bool,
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
            std::thread::spawn(inner::sweep);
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
        std::thread::spawn(move || if let Some(c) = code() { p.send(News::Code(c)) });
        let t = I18n::new(settings::lang());
        dh_core::ui::set_words(ctx, &t);
        let mut a = Self {
            t, prefs: if cfg!(test) { Default::default() } else { settings::load("files") }, tabs: vec![Tab { id: 1, ..Default::default() }], now: 0, ids: 1, news, post, window, guests: Default::default(), thumbs, pics: HashMap::new(), drives: vec![], places: disk::places(), undo: vec![], undoing: None, undo_next: 0, cutting: None, closed: vec![], ways: vec![], asking: Default::default(), busy: 0, toast: None, cut: None, doomed: None, risky: None, rename: None, word: None, words: vec![], jobs: vec![], outs: vec![], to: Default::default(), address: None, to_find: false, watch: Default::default(), seen: Arc::new(AtomicBool::new(true)), look: Look::default(), drag: None, band: None, typed: Default::default(), lifted: false, title: String::new(), paste: false, pasted: false, letter: false, out: false, lent: None, hand: None, held: false, drops: vec![], over: None, code: None, shot: None, leaving: false, tasks: vec![], failed: None, every: false, leave: false, show: Show::default(),
        };
        a.look_drives();
        a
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
        self.ask(l, None, false);
    }
    /// What the person wrote in the address.
    pub fn visit(&mut self, s: String) {
        let d = self.here().dir.clone().or_else(|| std::env::var_os("USERPROFILE").map(Into::into)).unwrap_or_default();
        // as in the explorer of Windows: a prompt that begins in this folder
        match (s.trim().to_lowercase().as_str(), std::env::var_os("SystemRoot").map(PathBuf::from)) {
            ("cmd", Some(w)) => shell::start(w.join(r"System32\cmd.exe"), String::new(), d),
            ("powershell", Some(w)) => shell::start(w.join(POWERSHELL), String::new(), d),
            ("wt", _) => self.terminal(d),
            _ => self.ask(vec![s], Some(d), true),
        }
    }
    fn terminal(&self, d: PathBuf) {
        // by its whole path: a program with that name in the folder is not the one that is wanted
        let windows = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_default().join(POWERSHELL);
        let wt = dh_core::sys::on_path("wt.exe");
        let args = if wt.is_some() { wt_args(&d) } else { String::new() };
        shell::start(wt.unwrap_or(windows), args, d);
    }
    /// The disk tells what each one is, away from the window: another computer may take half a minute to say no.
    fn ask(&mut self, l: Vec<String>, from: Option<PathBuf>, typed: bool) {
        if l.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        let post = self.post.clone();
        std::thread::spawn(move || {
            let ways = l.iter().filter_map(|s| {
                // as the one of Windows: the folder, with this chosen in it
                let only = s.strip_prefix("/select,");
                let Some(p) = disk::place(only.unwrap_or(s), from.as_deref()) else {
                    if s.trim().len() > 6 {
                        shell::windows_shows(s); // `shell:RecycleBinFolder` and others that are not on a disk
                    }
                    return None;
                };
                let path = disk::real(p);
                Some(Way { file: path.is_file() && (only.is_some() || !inner::is(&path)) || only.is_some() && path.exists() && path.parent().is_some(), path, typed })
            }).collect();
            if tx.send(ways).is_ok() {
                post.wake();
            }
        });
        // nearly always it is known at once, and nothing blinks
        if let Ok(w) = rx.recv_timeout(Duration::from_millis(250)) { self.follow(w) } else { self.ways.push(rx) }
    }
    fn follow(&mut self, l: Vec<Way>) {
        for w in l {
            let dir = if w.file { w.path.parent().map(Path::to_path_buf) } else { Some(w.path.clone()) };
            if w.typed {
                self.go(dir);
                if w.file {
                    self.open(vec![w.path], false);
                }
                continue;
            }
            // the one that is there already
            if let Some(n) = self.tabs.iter().position(|t| t.dir.is_some() && t.dir == dir) {
                self.now = n;
            } else {
                if self.here().dir.is_some() {
                    self.new_tab();
                }
                self.go(dir);
            }
            if w.file {
                self.tab().find.clear();
                self.sifted();
                self.tab().want = vec![w.path];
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
        for k in self.thumbs.forget(|_| false) {
            self.pics.remove(&k);
        }
        self.end_name();
        (self.address, self.band) = (None, None);
        let t = self.tab();
        if let Some(s) = t.looking.take() {
            s.store(true, Relaxed);
        }
        t.items.clear();
        t.shown.clear();
        t.find.clear();
        (t.hits, t.cursor, t.anchor, t.error, t.branch, t.scroll_to, t.packed) = (None, None, 0, None, None, Some(0.0), false);
        self.load();
    }
    /// Opened lately, or (false) not there any more.
    fn recent(&mut self, d: &Path, there: bool) {
        // a name that is not a text would not let any preference be written
        if there && self.prefs.recent.first().is_some_and(|r| r == d) || d.to_str().is_none() {
            return;
        }
        let was = self.prefs.recent.len();
        self.prefs.recent.retain(|r| r != d);
        if there {
            self.prefs.recent.insert(0, d.into());
            self.prefs.recent.truncate(12);
        }
        if there || self.prefs.recent.len() != was {
            self.save();
        }
    }
    /// Everything on the screen again, also what a search shows.
    fn reload(&mut self) {
        if self.here().hits.is_some() { self.deep() } else { self.load() }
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
            post.send(News::Read { tab, seq, got, order, print, branch: disk::branch(&d) });
        });
    }
    pub fn look_drives(&mut self) {
        // the ones of other computers on their own: one that is off would hold all the others for half a minute
        for net in [false, true] {
            let (post, asking) = (self.post.clone(), self.asking[usize::from(net)].clone());
            if !asking.swap(true, Relaxed) {
                std::thread::spawn(move || {
                    let l = disk::drives(net);
                    asking.store(false, Relaxed);
                    post.send(News::Drives(net, l));
                });
            }
        }
    }
    /// The folder on the screen, once a second while somebody can see it.
    fn keep_looking(&self) {
        let (w, seen, post) = (Arc::downgrade(&self.watch), self.seen.clone(), self.post.clone());
        std::thread::spawn(move || {
            let (mut slow, mut letters) = (0, disk::letters());
            loop {
                std::thread::sleep(Duration::from_millis(1000));
                let Some(w) = w.upgrade() else { return };
                if std::mem::replace(&mut letters, disk::letters()) != letters {
                    post.send(News::Plugged);
                }
                let (tab, dir, hidden, seq, print, order, bad) = {
                    let w = w.lock().unwrap_or_else(|e| e.into_inner());
                    (w.tab, w.dir.clone(), w.hidden, w.seq, w.print, w.order, w.bad)
                };
                slow = if slow > 0 { slow - 1 } else { 0 };
                let Some(d) = dir.filter(|_| seen.load(Relaxed) && slow == 0) else { continue };
                let from = std::time::Instant::now();
                let got = disk::read(&d, hidden);
                // a large folder or a slow disk is not asked all the time
                slow = (from.elapsed().as_millis() / 10).min(30) as u32;
                match got {
                    // deleted, or its disk was taken out: files that are gone do not stay on the screen
                    Err(e) => if !bad {
                        post.send(News::Read { tab, seq, got: Err(e), order, print: 0, branch: None });
                    },
                    Ok(mut l) => {
                        let now = disk::print(&l);
                        if now != print || bad {
                            disk::sort(&mut l, order);
                            post.send(News::Read { tab, seq, got: Ok(l), order, print: now, branch: disk::branch(&d) });
                        }
                    }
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
        (t.looking, t.hits, t.loading, t.more, t.scroll_to) = (Some(stop.clone()), Some(vec![]), false, false, Some(0.0));
        t.sift();
        std::thread::spawn(move || {
            let more = disk::search(&d, &words, hidden, &stop, |list| post.send(News::Found { tab, seq, list, end: None }));
            post.send(News::Found { tab, seq, list: vec![], end: Some(more) });
        });
    }
    /// After something changed among what a search found: only those are looked at again, and not the whole disk.
    fn found_again(&mut self) {
        let t = self.tab();
        let Some(root) = t.dir.clone().filter(|_| t.looking.is_none()) else { return self.deep() };
        t.seq += 1;
        let (tab, seq, mut seen) = (t.id, t.seq, HashSet::new());
        let l: Vec<PathBuf> = t.list().iter().map(|e| &e.path).chain(&t.want).filter(|p| seen.insert(*p)).cloned().collect();
        let post = self.post.clone();
        std::thread::spawn(move || post.send(News::Again { tab, seq, list: l.iter().filter_map(|p| Entry::again(p, &root)).collect() }));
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

    fn was(&self) -> Was {
        (self.here().paths().into_iter().collect(), self.here().find.clone())
    }
    fn talk(&mut self) -> Arc<Talk> {
        let post = self.post.clone();
        let t = Arc::new(Talk::new(move || post.wake()));
        self.tasks.push(t.clone());
        t
    }
    pub fn work(&mut self, what: Do, did: Did) {
        let (post, over, was, talk) = (self.post.clone(), self.window, self.was(), self.talk());
        self.busy += 1;
        std::thread::spawn(move || {
            let end = End(talk);
            let d = shell::work(what, over, &end.0);
            drop(end); // the window knows by this that it ended
            post.send(News::Done(d, did, was));
        });
    }
    /// Closed in the middle: it ends out of the way, or what is left of it is not done.
    pub fn go_away(&mut self, stop: bool) {
        self.leaving = true;
        if stop {
            self.tasks.iter().for_each(|t| t.stop.store(true, Relaxed));
            self.jobs.iter().for_each(|j| j.0.stop.store(true, Relaxed));
            shell::hide(self.window);
        } else {
            shell::show(self.window, true);
        }
    }
    pub fn news(&mut self, ctx: &egui::Context) {
        for rx in std::mem::take(&mut self.ways) {
            match rx.try_recv() {
                Ok(l) => self.follow(l),
                Err(std::sync::mpsc::TryRecvError::Empty) => self.ways.push(rx),
                Err(_) => {}
            }
        }
        while let Ok(n) = self.news.try_recv() {
            match n {
                News::Read { tab, seq, got, order, print, branch } => {
                    let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.seq == seq) else { continue };
                    (t.loading, t.branch, t.print) = (false, branch, print);
                    let Some(d) = t.dir.clone() else { continue };
                    let (there, file) = (got.is_ok(), inner::at(&d).map(|x| x.0));
                    t.packed = file.is_some();
                    let locked = file.filter(|_| got.as_ref().is_err_and(|e| matches!(failed(e), Some(Fail::Locked))));
                    match got {
                        Err(e) => {
                            t.items.clear();
                            t.sift();
                            t.error = Some(why(&self.t, &e));
                        }
                        Ok(mut l) => {
                            // it may have been read before the person changed the order
                            if (order.by, order.down, order.group) != (t.order.by, t.order.down, t.order.group) {
                                disk::sort(&mut l, t.order);
                            }
                            let old: HashMap<&Path, u64> = t.items.iter().filter(|e| e.kind.pictured()).map(|e| (&*e.path, e.time)).collect();
                            let other: HashSet<PathBuf> = l.iter().filter(|e| old.get(&*e.path).is_some_and(|o| *o != e.time)).map(|e| e.path.clone()).collect();
                            if !other.is_empty() {
                                self.pics.retain(|k, _| !other.contains(&k.0));
                            }
                            t.error = None;
                            let want = std::mem::take(&mut t.want);
                            if t.hits.is_some() {
                                t.items = l;
                            } else {
                                if !want.is_empty() {
                                    t.find.clear();
                                }
                                t.renew(l, want);
                            }
                        }
                    }
                    self.recent(&d, there);
                    if let Some(f) = locked && !self.leaving {
                        let wrong = inner::forget(&f);
                        self.ask_word(Work::Look(d), wrong);
                    }
                }
                News::Found { tab, seq, list, end } => {
                    let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.seq == seq) else { continue };
                    if let Some(h) = &mut t.hits && !list.is_empty() {
                        h.extend(list);
                        t.reorder();
                    }
                    if let Some(more) = end {
                        (t.looking, t.more) = (None, more);
                    }
                }
                News::Again { tab, seq, mut list } => {
                    let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab && t.seq == seq && t.hits.is_some()) else { continue };
                    let want = std::mem::take(&mut t.want);
                    disk::sort(&mut list, t.order);
                    t.renew(list, want);
                }
                News::Done(d, did, was) => self.done(d, did, &was, ctx),
                News::Drives(net, l) => {
                    self.drives.retain(|d| (d.icon == "Network") != net);
                    self.drives.extend(l);
                    self.drives.sort_by(|a, b| a.root.cmp(&b.root));
                }
                News::Plugged => self.look_drives(),
                News::Leads(tab, d) => if self.here().id == tab { self.go(Some(d)) },
                News::Thumb(p, side, i) => {
                    // forgotten while it was being made: not needed any more
                    if let Some(x) = self.pics.get_mut(&(p.clone(), side)) {
                        x.0 = i.map(|i| ctx.load_texture(p.to_string_lossy(), i, egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear))));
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
                News::Lent(_, l, Then::Open) => l.into_iter().for_each(|p| self.open(vec![p], true)), // its name was asked about before
                News::Lent(_, l, Then::Copy) => {
                    (self.cut, self.toast) = (None, None);
                    if shell::copy(self.window, &l, false).is_some() {
                        self.say(self.t.tx("Copiado. Cole onde quiser.", "Copied. Paste it where you want.").to_string(), 4.0);
                    }
                }
                News::Lent(from, l, Then::Drag) => {
                    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
                    if [VK_LBUTTON, VK_RBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0) {
                        (self.hand, self.toast) = (Some(l.clone()), None);
                    } else {
                        self.say(self.t.tx("Pronto: agora arraste de novo", "Ready: now drag it again").to_string(), 6.0);
                    }
                    self.lent = Some((from, l));
                }
            }
        }
    }
    fn done(&mut self, d: Done, did: Did, was: &Was, ctx: &egui::Context) {
        let gave_up = d.stopped && d.new.is_empty() && d.back.is_empty();
        if did == Did::Undone {
            self.undoing = None;
            if !d.left.is_empty() {
                self.undo.push(d.left.clone()); // given up, or in use: it can still go back
                self.undo_next = 0;
            }
        }
        if did == Did::Moved && let Some((l, n)) = self.cutting.take() && gave_up && n == shell::clip_number() {
            // nothing was moved: what was cut can still be pasted
            self.cut = shell::copy(self.window, &l, true).map(|n| (l.into_iter().collect(), n));
        }
        self.busy = self.busy.saturating_sub(1);
        let until = ctx.input(|i| i.time) + 6.0;
        if !d.back.is_empty() {
            self.undo.push(d.back.clone());
            if self.undo.len() > 40 {
                self.undo.remove(0);
            }
        }
        // what joined a folder or took the place of a file has nowhere to go back to
        let lost = if did == Did::Undone { 0 } else { d.new.len().saturating_sub(d.back.iter().filter(|b| !matches!(b, Back::Dir(_))).count()) };
        let nothing = lost == 0 && d.back.is_empty();
        if lost > 0 && d.back.is_empty() {
            self.undo.push(vec![]); // the next Ctrl+Z is about this one: it must not take back the one before
        }
        let joined = match lost {
            0 => String::new(),
            1 => self.t.tx(". 1 substituiu o que já estava lá, ou se juntou a ele, e não volta com o Desfazer", ". 1 replaced what was there already, or joined it, and does not come back with Undo").into(),
            n => format!(". {n} {}", self.t.tx("substituíram o que já estava lá, ou se juntaram a ele, e não voltam com o Desfazer", "replaced what was there already, or joined it, and do not come back with Undo")),
        };
        if !d.failed.is_empty() {
            self.failed = Some(Failed { list: d.failed, again: d.again, did });
        }
        if let Some(e) = d.error {
            self.toast = Some((e, false, until + 4.0));
        } else if let (Did::Binned, false) = (did, d.back.is_empty()) {
            let n = d.back.len();
            self.toast = Some((if n == 1 { self.t.tx("1 item na Lixeira", "1 item in the Recycle Bin").into() } else { format!("{n} {}", self.t.tx("itens na Lixeira", "items in the Recycle Bin")) }, true, until));
        } else if gave_up {
            // the person closed the window of Windows, and knows it
        } else if let (Did::Moved, false) = (did, d.new.is_empty()) {
            let n = d.new.len();
            self.toast = Some((if n == 1 { self.t.tx("1 item movido", "1 item moved").into() } else { format!("{n} {}", self.t.tx("itens movidos", "items moved")) } + &joined, !d.back.is_empty(), until + if joined.is_empty() { 0.0 } else { 4.0 }));
        } else if did == Did::Quiet && !joined.is_empty() {
            self.toast = Some((joined.trim_start_matches(". ").into(), !d.back.is_empty(), until + 4.0));
        } else if did == Did::Ended && !d.back.is_empty() {
            self.toast = Some((self.t.tx("O final do nome mudou: o arquivo pode abrir em outro programa, ou não abrir", "The end of the name changed: the file may open in another program, or not at all").into(), true, until + 2.0));
        } else if did == Did::Undone && !d.left.is_empty() {
            self.toast = Some((self.t.tx("Só uma parte voltou. O Desfazer ainda pode trazer o resto.", "Only a part went back. Undo can still bring the rest.").into(), true, until));
        } else if did == Did::Undone {
            let s = self.t.tx("Desfeito", "Undone");
            self.toast = Some(if d.gone == 0 { (s.into(), false, until - 3.0) } else { (format!("{s}. {} {}", self.t.tx("Não estavam mais lá:", "Not there any more:"), d.gone), false, until) });
        } else if matches!(did, Did::Unpacked | Did::Packed) && !d.new.is_empty() {
            let one = d.new.first().filter(|_| d.new.len() == 1).map(|p| format!(": {}", named(p))).unwrap_or_default();
            self.toast = Some((format!("{}{one}", if did == Did::Packed { self.t.tx("Compactado", "Compressed") } else { self.t.tx("Extraído", "Extracted") }) + &joined, !d.back.is_empty(), until + if joined.is_empty() { 0.0 } else { 4.0 }));
        } else if let Some(s) = wrong(&self.t, did) {
            self.toast = Some((s.into(), false, until + 2.0));
        }
        let made = did == Did::Made && !d.new.is_empty();
        if made {
            self.rename = d.new.first().map(|p| Rename { path: p.clone(), text: named(p), first: true, many: vec![] });
        }
        if self.here().dir.is_some() {
            let here = self.here().dir.clone();
            let deep = self.here().hits.is_some();
            let new: Vec<PathBuf> = d.new.into_iter().chain(d.joined).filter(|p| deep || p.parent().map(Path::to_path_buf) == here).collect();
            // what the person chose while it worked stays chosen: the next key would do something to files that they did not choose
            if !new.is_empty() && (made || self.here().find == was.1 && self.here().chosen().all(|e| was.0.contains(&e.path))) {
                self.tab().want = new;
            }
            if deep { self.found_again() } else { self.load() }
        }
        self.look_drives();
        if did != Did::Undone && nothing {
            self.undo_next = 0; // asked for while it worked, and there is nothing of it to take back
        }
        if self.busy == 0 && self.undo_next > 0 {
            self.undo_next -= 1;
            self.act(Act::Undo, ctx);
        }
    }
    fn say(&mut self, s: impl Into<String>, secs: f64) {
        self.toast = Some((s.into(), false, self.post.1.input(|i| i.time) + secs));
    }

    /// Would it change an archive?
    fn shut(&self, a: &Act) -> bool {
        let to = match a {
            Act::PasteIn(d) | Act::Take(_, d) | Act::Drop(_, d, _) => Some(d),
            Act::Paste | Act::Folder | Act::File | Act::Cut | Act::Bin | Act::Delete | Act::Rename | Act::Pack(..) | Act::With | Act::Admin | Act::Terminal | Act::Code | Act::Props(None) | Act::More(None) => self.here().dir.as_ref(),
            _ => None,
        };
        to.is_some_and(|d| inner::at(d).is_some())
    }
    pub fn act(&mut self, a: Act, ctx: &egui::Context) {
        if self.shut(&a) {
            if let Act::Drop(l, ..) = &a && let Some(d) = loose::home(l) {
                loose::leave(&d);
            }
            return self.say(self.t.tx("Dentro de um compactado dá para ver, abrir, copiar e arrastar para fora. Para mudar, extraia antes.", "Inside an archive you can look, open, copy and drag out. To change it, extract it first.").to_string(), 7.0);
        }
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
                self.reload();
                self.look_drives();
            }
            Act::Open => {
                let (dirs, files): (Vec<_>, Vec<_>) = self.here().chosen().map(|e| (e.dir || e.kind == Kind::Archive && inner::is(&e.path), e.path.clone())).partition(|e| e.0);
                if files.len() > 20 || dirs.len() > 12 {
                    return self.say(self.t.tx("É muita coisa para abrir de uma vez. Escolha até 20 arquivos ou 12 pastas.", "That is too much to open at once. Choose up to 20 files or 12 folders.").to_string(), 6.0);
                }
                self.open(files.into_iter().map(|f| f.1).collect(), false);
                let mut dirs = dirs.into_iter().map(|d| d.1);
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
                self.end_name();
                self.address = None;
                if self.here().hits.is_none() {
                    self.load();
                }
            }
            Act::Close(n) => {
                if self.tabs.len() == 1 {
                    return ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if n < self.tabs.len() {
                    self.end_name(); // what was being written in it
                    let mut t = self.tabs.remove(n);
                    if let Some(s) = t.looking.take() {
                        s.store(true, Relaxed);
                    }
                    if t.dir.is_some() {
                        self.closed.push((n, Tab { id: t.id, dir: t.dir, back: t.back, next: t.next, order: t.order, ..Default::default() }));
                        if self.closed.len() > 20 {
                            self.closed.remove(0);
                        }
                    }
                    if self.now > n || self.now == self.tabs.len() {
                        self.now -= 1;
                    }
                    if self.here().hits.is_none() {
                        self.load();
                    }
                }
            }
            Act::Others(n) => {
                for k in (0..self.tabs.len()).rev().filter(|k| *k != n) {
                    self.act(Act::Close(k), ctx);
                }
            }
            Act::Reopen => if let Some((n, t)) = self.closed.pop() {
                self.now = n.min(self.tabs.len());
                self.tabs.insert(self.now, t);
                self.arrive();
            },
            Act::Copy | Act::Cut => {
                let l = self.here().paths();
                if l.first().is_some_and(|p| inner::at(p).is_some_and(|x| !x.1.as_os_str().is_empty())) {
                    self.pack(vec![Work::Lend(l, Then::Copy)], None);
                } else if !l.is_empty() {
                    let n = shell::copy(self.window, &l, a == Act::Cut);
                    self.cut = n.filter(|_| a == Act::Cut).map(|n| (l.into_iter().collect(), n));
                }
            }
            Act::Paste => if let Some(d) = self.here().dir.clone() {
                self.act(Act::PasteIn(d), ctx);
            },
            Act::PasteIn(d) => {
                let Some((l, cut)) = shell::paste(self.window) else {
                    if loose::on_clipboard() {
                        self.work(Do::Loose(d, None), Did::Quiet);
                    }
                    return;
                };
                if !cut {
                    return self.work(Do::Copy(l, d), Did::Quiet);
                }
                if l.iter().all(|p| p.parent() == Some(&d)) {
                    return; // already here, and still cut
                }
                shell::clear(self.window);
                self.cut = None;
                self.cutting = Some((l.clone(), shell::clip_number()));
                self.work(Do::Move(l, d), Did::Moved);
            }
            Act::Bin => {
                let l = self.here().paths();
                if l.iter().any(|p| shell::binless(p)) {
                    self.doomed = Some(l); // nothing takes them back from there: as with Shift
                } else if !l.is_empty() {
                    self.work(Do::Bin(l), Did::Binned);
                    self.tab().none(); // the key pressed twice would look for them again
                }
            }
            Act::Delete => {
                let l = self.here().paths();
                self.doomed = (!l.is_empty()).then_some(l);
            }
            Act::Rename => {
                let l = self.here().paths();
                if l.iter().any(|p| p.parent() != l[0].parent()) {
                    return self.say(self.t.tx("Só dá para renomear juntos os que estão na mesma pasta", "Only the ones in the same folder can be renamed together").to_string(), 6.0);
                }
                let t = self.tab();
                // of many, the one with the cursor is written, and the others take its name
                let one = t.cursor.filter(|c| t.at(*c).is_some_and(|e| e.on)).or_else(|| t.find_path(l.first()?));
                if let Some(n) = one {
                    (t.cursor, t.follow) = (Some(n), true);
                    let r = t.at(n).map(|e| Rename { path: e.path.clone(), text: e.name.clone(), first: true, many: if l.len() > 1 { l } else { vec![] } });
                    self.rename = r;
                }
            }
            Act::Folder | Act::File => if let Some(d) = self.here().dir.clone() {
                // it has to be in sight to get its name
                if !self.here().find.is_empty() {
                    self.tab().find.clear();
                    self.sifted();
                }
                let t = &self.t;
                self.work(if a == Act::Folder { Do::Folder(d, t.tx("Nova pasta", "New folder").into()) } else { Do::File(d, t.tx("Novo arquivo.txt", "New file.txt").into()) }, Did::Made);
            },
            Act::Undo => {
                self.toast = None;
                // it would take back what was done before the one that is still going on
                if self.busy > 0 && self.undoing.is_none() {
                    if !self.jobs.is_empty() || self.tasks.iter().any(|t| !t.ended.load(Relaxed) && tell::long(t)) {
                        return self.say(self.t.tx("Para desfazer, espere terminar o que está em andamento, ou pare", "To undo, wait for what is going on to end, or stop it").to_string(), 6.0);
                    }
                    self.undo_next = 1; // about to end: then it is the one that goes back
                    return;
                }
                if self.undoing.is_some() {
                    self.undo_next = (self.undo_next + 1).min(self.undo.len());
                } else if let Some(b) = self.undo.pop() {
                    if b.is_empty() {
                        self.undo_next = 0;
                        let s = self.t.tx("O último passo substituiu o que já estava lá, ou se juntou a ele, e não dá para desfazer", "The last step replaced what was there already, or joined it, and cannot be undone").to_owned();
                        return self.say(s, 6.0);
                    }
                    self.undoing = Some(b.clone());
                    self.work(Do::Undo(b), Did::Undone);
                }
            }
            Act::Props(p) => {
                let l = self.those(p);
                if !l.is_empty() {
                    shell::properties(l);
                }
            }
            Act::With => if let Some(e) = self.here().chosen().find(|e| !e.dir) {
                shell::open_with(e.path.clone());
            },
            Act::Admin => if let Some(e) = self.here().chosen().find(|e| !e.dir) {
                shell::as_administrator(e.path.clone());
            },
            Act::More(p) => {
                let l = self.those(p);
                if !l.is_empty() {
                    shell::menu(l, || {}); // what it changes, the watcher sees
                }
            }
            Act::Terminal => if let Some(d) = self.folder() {
                self.terminal(d);
            },
            Act::Code => if let (Some(d), Some(c)) = (self.here().chosen().next().map(|e| e.path.clone()).or_else(|| self.here().dir.clone()), self.code.clone()) {
                let s = d.display().to_string();
                shell::start(c, format!("\"{}{}\"", s, if s.ends_with('\\') { "\\" } else { "" }), self.here().dir.clone().unwrap_or(d));
            },
            Act::Path => {
                let l = self.those(None);
                ctx.copy_text(l.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n"));
            }
            Act::Pin(p) => if !self.prefs.pins.contains(&p) && p.to_str().is_some() {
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
                let l = self.packed().map_or_else(|| self.archives(), |f| vec![f]);
                self.pack(l.into_iter().map(|p| Work::Out(p, to.clone())).collect(), None);
            }
            Act::UnpackTo => {
                let file = self.packed();
                self.outs = match &file {
                    Some(f) => Some(self.here().paths()).filter(|l| !l.is_empty()).unwrap_or_else(|| vec![f.clone()]),
                    None => self.archives(),
                };
                let dir = file.and_then(|f| f.parent().map(Path::to_path_buf)).or_else(|| self.here().dir.clone());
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
            // only the one that the foot shows: the others go on, and get there after it
            Act::Stop => if let Some(j) = self.jobs.first() {
                j.0.stop.store(true, Relaxed);
            },
            Act::Hidden => {
                self.prefs.hide = !self.prefs.hide;
                self.reload();
            }
            Act::Preview => {
                self.prefs.preview = !self.prefs.preview;
                self.save();
            }
            Act::Address => self.address = Some(self.here().dir.as_ref().map_or(String::new(), |d| d.display().to_string())),
            Act::Find => self.to_find = self.here().dir.is_some(),
            Act::Deep => self.deep(),
            Act::Take(h, to) => self.work(Do::Loose(to, Some(h)), Did::Quiet),
            Act::Unhanded(why) => self.say(format!("{}. {why}", self.t.tx("O outro programa não entregou os arquivos", "The other program did not hand the files over")), 8.0),
            Act::Drop(l, to, cut) => {
                // into itself, or where it already is
                let l: Vec<PathBuf> = l.into_iter().filter(|p| !to.starts_with(p) && !(cut && p.parent() == Some(&to))).collect();
                if l.first().is_some_and(|p| loaned(p)) {
                    self.pack(vec![Work::Some(l, to)], None);
                } else if !l.is_empty() {
                    if cut { self.work(Do::Move(l, to), Did::Moved) } else { self.work(Do::Copy(l, to), Did::Quiet) }
                }
            }
            Act::Windows => {
                let d = self.packed().or_else(|| self.here().dir.clone()).map_or_else(|| "shell:MyComputerFolder".into(), |d| d.display().to_string());
                shell::windows_shows(&d);
            }
            Act::Trash => shell::windows_shows("shell:RecycleBinFolder"),
            Act::EmptyTrash => shell::empty_bin(),
        }
    }
    /// This one, or the chosen ones, or the folder on the screen.
    fn those(&self, p: Option<PathBuf>) -> Vec<PathBuf> {
        let l = p.map_or_else(|| self.here().paths(), |p| vec![p]);
        if l.is_empty() { self.here().dir.clone().into_iter().collect() } else { l }
    }
    /// As a double click. `sure`: a program that looks like something else was asked about.
    pub fn open(&mut self, l: Vec<PathBuf>, sure: bool) {
        if !sure && l.iter().any(|p| disk::trick(&named(p))) {
            self.risky = Some(l);
        } else if l.first().is_some_and(|p| loaned(p)) {
            self.pack(vec![Work::Lend(l, Then::Open)], None);
        } else if let [one] = &l[..] && inner::is(one) {
            self.go(Some(one.clone())); // one that was inside another
        } else if let [one] = &l[..] && one.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            let (p, post, tab) = (one.clone(), self.post.clone(), self.here().id);
            std::thread::spawn(move || match shell::leads(&p) {
                Some(d) => post.send(News::Leads(tab, d)),
                None => shell::open(vec![p]),
            });
        } else if !l.is_empty() {
            shell::open(l);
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
        if let Some(d) = self.here().dir.clone().filter(|d| d.to_str().is_some()) {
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
    /// The archive on the screen.
    fn packed(&self) -> Option<PathBuf> {
        self.here().dir.as_ref().and_then(|d| inner::at(d)).map(|x| x.0)
    }
    fn archives(&self) -> Vec<PathBuf> {
        let l: Vec<&Entry> = self.here().chosen().filter(|e| !e.dir && pack::opens(&e.name)).collect();
        // all the parts of one: the first calls the others
        l.iter().filter(|e| l.len() == 1 || !pack::later(&e.name)).map(|e| e.path.clone()).collect()
    }
    pub fn ask_word(&mut self, what: Work, wrong: bool) {
        let w = Word { what, text: String::new(), wrong, first: true };
        if self.word.is_some() { self.words.insert(0, w) } else { self.word = Some(w) }
    }
    /// One after the other. What asks for a password asks at its turn, and the others go on.
    pub fn pack(&mut self, l: Vec<Work>, word: Option<String>) {
        let Some(first) = l.first() else { return };
        if let (Work::Look(_), Some(w)) = (first, &word) {
            inner::keep(&first.about(), w);
            return self.load();
        }
        let (name, did) = match first {
            Work::In(_, p) => (format!("{} {}", self.t.tx("Compactando", "Compressing"), named(p)), Did::Packed),
            w => (format!("{} {}", self.t.tx("Extraindo", "Extracting"), if l.len() == 1 { named(&w.about()) } else { format!("{} {}", l.len(), self.t.tx("arquivos", "files")) }), if matches!(w, Work::Lend(..)) { Did::Quiet } else { Did::Unpacked }),
        };
        let (job, post, over, was, talk) = (Arc::new(Job::default()), self.post.clone(), self.window, self.was(), self.talk());
        self.jobs.push((job.clone(), name));
        self.busy += 1;
        std::thread::spawn(move || {
            let last = End(talk);
            let (mut all, mut end, many) = (Done::default(), did, l.len() as u32);
            let (t, mut bad) = (I18n::new(settings::lang()), Vec::<(String, String)>::new());
            for (n, w) in l.into_iter().enumerate() {
                let tell = |p: u32| {
                    job.part.store((n as u32 * 100 + p) / many, Relaxed);
                    post.wake();
                };
                tell(0);
                let name = named(&w.about());
                match pack::work(&w, word.as_deref(), &job, over, &last.0, &tell) {
                    Ok(d) => {
                        if let Work::Lend(from, then) = w {
                            post.send(News::Lent(from, d.new, then));
                            continue;
                        }
                        all.new.extend(d.new);
                        all.back.extend(d.back);
                        all.error = d.error.or(all.error);
                        all.failed.extend(d.failed); // where they came from is gone: nothing to try again
                        if last.0.stopped() { break }
                    }
                    Err(Fail::Stopped) => break,
                    Err(Fail::Locked) => post.send(News::Locked(w, word.is_some())),
                    // of many, which one it was
                    Err(f @ (Fail::Broken | Fail::Empty)) => {
                        end = if f == Fail::Broken { Did::Broken } else { Did::Empty };
                        bad.push((name, wrong(&t, end).unwrap_or_default().into()));
                    }
                    Err(Fail::Letters) => end = Did::Letters,
                    Err(Fail::NoWord) => end = Did::NoWord,
                    Err(Fail::Full) => {
                        end = Did::Full;
                        break;
                    }
                    Err(Fail::Say(s)) => bad.push((name, s)),
                }
            }
            if many == 1 && end == did {
                all.error = bad.pop().map(|b| b.1).or(all.error);
            } else if many > 1 && !bad.is_empty() {
                let more = if bad.len() > 3 { format!("\n… (+{})", bad.len() - 3) } else { String::new() };
                all.error = Some(bad.iter().take(3).map(|(n, s)| format!("{n}: {s}")).collect::<Vec<_>>().join("\n") + &more);
            }
            drop((job, last)); // the window knows by this that it ended
            post.send(News::Done(all, end, was));
        });
    }
    /// The one folder that is chosen, or the one on the screen.
    fn folder(&self) -> Option<PathBuf> {
        self.here().chosen().find(|e| e.dir).map(|e| e.path.clone()).or_else(|| self.here().dir.clone())
    }
    pub fn closed_none(&self) -> bool {
        self.closed.is_empty()
    }
    pub fn here_id(&self) -> Option<u64> {
        self.tabs.get(self.now).map(|t| t.id)
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    fn save(&self) {
        if self.shot.is_none() && !cfg!(test) {
            settings::save_later("files", &self.prefs);
        }
    }
    /// Going elsewhere while a name is written: it is taken as it is.
    pub fn end_name(&mut self) {
        if let Some(x) = self.rename.take().filter(|x| !x.first) {
            self.renamed(&x);
        }
    }
    /// The name was written. False: it cannot be this one.
    pub fn renamed(&mut self, r: &Rename) -> bool {
        // Windows would take them away, and the name would not be the one that was written
        let (name, old) = (r.text.trim().trim_end_matches(['.', ' ']), named(&r.path));
        if name.is_empty() || name == old {
            return true;
        }
        if let Some(no) = refused(&self.t, name) {
            self.say(no, 6.0);
            return false;
        }
        if !r.many.is_empty() {
            self.work(Do::Number(r.many.clone(), name.into()), Did::Quiet);
            return true;
        }
        let file = self.tabs.iter().flat_map(|t| t.list()).any(|e| e.path == r.path && !e.dir);
        let ended = file && !disk::split(&old).1.eq_ignore_ascii_case(disk::split(name).1);
        self.work(Do::Rename(vec![(r.path.clone(), name.into())]), if ended { Did::Ended } else { Did::Quiet });
        true
    }
    /// Tab, while a name is written: the one after, or before.
    pub fn next_name(&mut self, p: &Path, back: bool) {
        let t = self.tab();
        let n = t.find_path(p).and_then(|n| if back { n.checked_sub(1) } else { Some(n + 1) });
        if let Some((n, e)) = n.and_then(|n| Some((n, t.at(n)?.clone()))) {
            t.choose(n);
            t.follow = true;
            // from the next picture on: in this one the Tab key still moves the keyboard elsewhere
            self.show.then = Some(Rename { path: e.path, text: e.name, first: true, many: vec![] });
        }
    }
    /// A picture of it, asked the first time.
    pub fn pic(&mut self, p: &Path, side: i32, icon: bool) -> Option<TextureHandle> {
        let (k, now) = ((p.to_path_buf(), side), self.post.1.cumulative_pass_nr());
        if let Some(t) = self.pics.get_mut(&k) {
            t.1 = now;
            return t.0.clone();
        }
        self.thumbs.ask(k.0.clone(), side, icon);
        self.pics.insert(k, (None, now));
        None
    }
    /// Ten thousand pictures that went by do not stay in the memory of the card, and the ones that nobody waits for are not made.
    fn tidy(&mut self) {
        const MOST: usize = 256 << 20;
        let now = self.post.1.cumulative_pass_nr();
        let pics = &self.pics;
        for k in self.thumbs.forget(|k| pics.get(k).is_some_and(|x| x.1 + 2 >= now)) {
            self.pics.remove(&k);
        }
        let size = |t: &Option<TextureHandle>| t.as_ref().map_or(200, |t| t.byte_size());
        let mut all: usize = self.pics.values().map(|x| size(&x.0)).sum();
        if all > MOST {
            let mut l: Vec<_> = self.pics.iter().filter(|x| x.1.1 + 2 < now).map(|(k, x)| (x.1, size(&x.0), k.clone())).collect();
            l.sort_by_key(|x| x.0);
            for (_, n, k) in l {
                if all <= MOST / 4 * 3 {
                    break;
                }
                self.pics.remove(&k);
                all -= n;
            }
        }
    }
    /// What the panel at the right shows follows what is chosen.
    fn look(&mut self) {
        let one = {
            let mut l = self.here().chosen();
            match (l.next(), l.next()) {
                (Some(e), None) => Some((e.path.clone(), e.dir, e.kind, e.away, e.time)),
                _ => None,
            }
        };
        let (of, packed) = ((one.as_ref().map_or(0, |o| o.4), self.prefs.preview), self.here().packed);
        let same = self.look.path.as_ref() == one.as_ref().map(|o| &o.0);
        if same && self.look.of == of {
            return;
        }
        if let Some(s) = self.look.stop.take() {
            s.store(true, Relaxed);
        }
        // changed while it is on the screen: what was there stays until the new one comes
        let old = if same { std::mem::take(&mut self.look) } else { Look::default() };
        self.look = Look { path: one.as_ref().map(|o| o.0.clone()), of, stop: None, ..old };
        let Some((p, dir, kind, ..)) = one.filter(|o| self.prefs.preview && !o.3) else { return };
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
        } else if !packed && matches!(kind, Kind::Text | Kind::Code | Kind::Other) {
            std::thread::spawn(move || {
                let s = disk::text(&p);
                post.send(News::Text(p, s));
            });
        }
    }
}

const POWERSHELL: &str = r"System32\WindowsPowerShell\v1.0\powershell.exe";
/// A `\` before the quote would be read as part of it, and after a `;` that is not marked comes another command.
fn wt_args(d: &Path) -> String {
    format!("-d \"{}\"", d.display().to_string().replace('\\', "/").replace(';', "\\;"))
}
/// It is on no disk, but in an archive.
pub fn loaned(p: &Path) -> bool {
    inner::at(p).is_some_and(|x| !x.1.as_os_str().is_empty())
}
/// What was wrong with the archive, when it was one.
fn failed(e: &std::io::Error) -> Option<&Fail> {
    e.get_ref().and_then(|e| e.downcast_ref())
}
/// Why a folder could not be read, in the words of a person.
fn why(t: &I18n, e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match failed(e) {
        Some(Fail::Locked) => return t.tx("Ele tem senha. Aperte F5 para escrever.", "It has a password. Press F5 to write it.").into(),
        Some(Fail::Broken) => return wrong(t, Did::Broken).unwrap_or_default().into(),
        _ => {}
    }
    match (e.kind(), e.raw_os_error()) {
        (_, Some(21)) => t.tx("Não há nenhum disco nesta unidade.", "There is no disk in this drive.").into(),
        (_, Some(53 | 54 | 59 | 64 | 67 | 121 | 1231 | 1232)) => t.tx("O outro computador não respondeu, ou não tem essa pasta.", "The other computer did not answer, or does not have that folder.").into(),
        (NotFound, _) => t.tx("Ela não existe mais, mudou de nome ou o disco dela foi retirado.", "It is not there any more, has another name or its disk was taken out.").into(),
        (PermissionDenied, _) => t.tx("O Windows não deixa a sua conta ver o que há aqui.", "Windows does not let your account see what is here.").into(),
        (NotADirectory, _) => t.tx("Isto não é uma pasta.", "This is not a folder.").into(),
        _ => e.to_string(),
    }
}
/// Why a file cannot have this name.
fn refused(t: &I18n, name: &str) -> Option<String> {
    if name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || name.chars().any(char::is_control) {
        return Some(format!("{} \\ / : * ? \" < > |", t.tx("Um nome não pode ter", "A name cannot have")));
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_uppercase();
    let port = stem.strip_prefix("COM").or(stem.strip_prefix("LPT")).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    if port || ["CON", "PRN", "AUX", "NUL"].contains(&&*stem) {
        return Some(format!("{stem}: {}", t.tx("o Windows guarda este nome para ele", "Windows keeps this name for itself")));
    }
    (name.encode_utf16().count() > 255).then(|| t.tx("O nome é longo demais: até 255 letras", "The name is too long: up to 255 letters").into())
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
        self.tasks.retain(|t| !t.ended.load(Relaxed));
        let slow = !self.jobs.is_empty() || self.tasks.iter().any(|t| tell::long(t) || t.asked().is_some());
        // a copy still going on ends before the program does: a short one without the window, and about a long one it asks
        if self.busy > 0 && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if slow {
                self.leave = true;
            } else if !self.leaving {
                self.leaving = true;
                shell::hide(self.window);
            }
        } else if self.leaving && self.busy > 0 {
            if self.tasks.iter().any(|t| t.asked().is_some()) {
                self.leaving = false; // it cannot go on without the person
                shell::show(self.window, false);
            }
        } else if self.leaving && self.failed.is_some() {
            self.leaving = false;
            shell::show(self.window, false);
        } else if self.leaving {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.seen.store(ctx.input(|i| i.viewport().visible()) != Some(false), Relaxed);
        self.watched();
    }
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.frame(ui);
        let ctx = ui.ctx().clone();
        let title = title(self.here().dir.as_deref());
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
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
    /// What the thread of `keep_looking` looks at from now on.
    fn watched(&self) {
        let t = self.here();
        *self.watch.lock().unwrap_or_else(|e| e.into_inner()) = Watch { tab: t.id, dir: t.dir.clone().filter(|_| !t.loading && t.hits.is_none() && self.rename.is_none()), hidden: !self.prefs.hide, seq: t.seq, print: t.print, order: t.order, bad: t.error.is_some() };
    }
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
        // coming back to the window: a card may have come or gone, and there may be more or less room
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
            self.look_drives();
        }
        if self.cut.as_ref().is_some_and(|c| c.1 != shell::clip_number()) {
            self.cut = None;
        }
        self.jobs.retain(|j| Arc::strong_count(&j.0) > 1);
        self.tasks.retain(|t| !t.ended.load(Relaxed));
        if let Some(d) = self.to.poll() {
            let l = std::mem::take(&mut self.outs);
            let l = if l.first().is_some_and(|p| loaned(p)) { vec![Work::Some(l, d)] } else { l.into_iter().map(|p| Work::Out(p, To::At(d.clone()))).collect() };
            self.pack(l, None);
        }
        self.look();
        let mut acts = self.keys(&ctx, paste);
        self.draw(ui, &mut acts);
        self.dragging(ui, &mut acts);
        for a in acts {
            self.act(a, &ctx);
        }
        self.tidy();
        if let Some(l) = self.hand.take() {
            self.carry(&l);
        }
    }
    /// The files left the window: from here Windows carries them. It returns when they are let go.
    pub fn carry(&mut self, l: &[PathBuf]) {
        (self.drag, self.out) = (None, false);
        let lent = self.lent.as_ref().filter(|x| x.0 == l && x.1.iter().all(|p| p.exists())).map(|x| x.1.clone());
        if lent.is_none() && l.first().is_some_and(|p| loaned(p)) {
            // Windows only carries what is on a disk: they come out first, and the button may still be down when they are there
            self.pack(vec![Work::Lend(l.into(), Then::Drag)], None);
            self.say(self.t.tx("Segure o botão: os arquivos estão saindo do compactado", "Keep the button down: the files are coming out of the archive").to_string(), 30.0);
        } else {
            shell::drag(self.window, lent.as_deref().unwrap_or(l));
        }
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
            a.watched();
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
        // a folder that took long to answer once is only looked at again after 30 s
        let end = std::time::Instant::now() + Duration::from_secs(45);
        while std::time::Instant::now() < end {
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
    fn the_window_has_the_name_of_its_folder() {
        assert_eq!(title(Some(Path::new(r"C:\Fotos\Praia"))), "Praia - DarkHub Files");
        assert_eq!((title(Some(Path::new("D:\\"))), title(None)), ("D: - DarkHub Files".into(), "DarkHub Files".into()));
        let long = title(Some(Path::new(&"x".repeat(250))));
        assert!(long.len() < 200 && long.ends_with(" - DarkHub Files"));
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
    fn the<'a>(h: &'a mut Harness<'static, Option<App>>) -> &'a mut App {
        h.state_mut().as_mut().unwrap()
    }
    fn write(h: &mut Harness<'static, Option<App>>, s: &str, end: Key) {
        h.step();
        h.step();
        h.event(Event::Text(s.into()));
        h.step();
        h.key_press(end);
        h.step();
    }
    #[test]
    fn a_name_that_cannot_be_is_written_again() {
        let t = Temp::new("badname").with(&["a.txt", "b.txt"]);
        let mut h = open(&t);
        let a = at(&h, "a.txt");
        press(&mut h, a, Modifiers::NONE);
        for bad in ["x?y", "NUL", "com1", "lpt9.old"] {
            h.key_press(Key::F2);
            write(&mut h, bad, Key::Enter);
            assert!(app(&h).rename.as_ref().is_some_and(|r| r.text.starts_with(bad)) && app(&h).toast.is_some(), "{bad}");
            h.key_press(Key::Escape);
            (0..3).for_each(|_| h.step());
            assert!(app(&h).rename.is_none());
        }
        assert!(t.0.join("a.txt").exists());
        // another tab before the end: the name is taken
        h.key_press(Key::F2);
        (0..3).for_each(|_| h.step());
        the(&mut h).rename.as_mut().unwrap().text = "a2.txt".into();
        h.step();
        let ctx = h.ctx.clone();
        the(&mut h).act(Act::Tab(None), &ctx);
        h.step();
        settle(&mut h, |a| a.busy == 0);
        assert!(app(&h).rename.is_none() && t.0.join("a2.txt").exists());
        the(&mut h).act(Act::Undo, &ctx);
        settle(&mut h, |a| a.busy == 0);
        the(&mut h).act(Act::Close(1), &ctx);
        settle(&mut h, |a| a.here().find_path(&t.0.join("a.txt")).is_some() && !a.here().loading);
        // the tab is closed before the end: the name is taken too
        the(&mut h).act(Act::Tab(Some(t.0.clone())), &ctx);
        settle(&mut h, |a| a.here().find_path(&t.0.join("a.txt")).is_some() && !a.here().loading);
        the(&mut h).rename = Some(Rename { path: t.0.join("a.txt"), text: "a3.txt".into(), first: false, many: vec![] });
        the(&mut h).act(Act::Close(1), &ctx);
        settle(&mut h, |a| a.busy == 0 && a.tabs.len() == 1);
        assert!(t.0.join("a3.txt").exists());
        the(&mut h).act(Act::Undo, &ctx);
        settle(&mut h, |a| a.busy == 0 && a.here().find_path(&t.0.join("a.txt")).is_some() && !a.here().loading);
        let a = at(&h, "a.txt");
        press(&mut h, a, Modifiers::NONE);
        // the file goes while its name is being written: the keyboard goes on
        h.key_press(Key::F2);
        (0..3).for_each(|_| h.step());
        std::fs::remove_file(t.0.join("a.txt")).unwrap();
        the(&mut h).load();
        settle(&mut h, |a| a.here().items.len() == 1);
        (0..3).for_each(|_| h.step());
        assert!(app(&h).rename.is_none());
        h.key_press(Key::ArrowDown);
        h.step();
        assert_eq!(chosen(&h), ["b.txt"]);
        // another end: it says so, and can go back
        h.key_press(Key::F2);
        (0..3).for_each(|_| h.step());
        the(&mut h).rename.as_mut().unwrap().text = "b.md".into();
        h.key_press(Key::Enter);
        settle(&mut h, |a| a.busy == 0 && a.here().items.iter().any(|e| e.name == "b.md"));
        assert!(app(&h).toast.as_ref().is_some_and(|x| x.1));
    }
    #[test]
    fn many_names_at_once_and_one_after_the_other() {
        let t = Temp::new("names").with(&["a.txt", "b.png", "c.txt", "foto (1).png"]);
        let mut h = open(&t);
        let (a, c) = (at(&h, "a.txt"), at(&h, "c.txt"));
        press(&mut h, a, Modifiers::NONE);
        press(&mut h, c, Modifiers::SHIFT);
        h.key_press(Key::F2);
        write(&mut h, "foto", Key::Enter);
        settle(&mut h, |a| a.busy == 0 && !a.here().loading && a.can_undo());
        assert_eq!(app(&h).here().items.iter().map(|e| &*e.name).collect::<Vec<_>>(), ["foto (1).png", "foto (1).txt", "foto (2).png", "foto (3).txt"]);
        assert_eq!(std::fs::read_to_string(t.0.join("foto (1).png")).unwrap(), "foto (1).png", "the one that was there stays");
        h.key_press_modifiers(Modifiers::CTRL, Key::Z);
        settle(&mut h, |a| a.busy == 0 && a.here().items.iter().any(|e| e.name == "b.png"));
        assert_eq!(app(&h).here().items.len(), 4);
        // a click on another file ends the name, and that one is not touched
        let (a, c, b) = (at(&h, "a.txt"), at(&h, "c.txt"), at(&h, "b.png"));
        press(&mut h, a, Modifiers::NONE);
        press(&mut h, c, Modifiers::CTRL | Modifiers::COMMAND);
        h.key_press(Key::F2);
        (0..3).for_each(|_| h.step());
        the(&mut h).rename.as_mut().unwrap().text = "w".into();
        h.step();
        press(&mut h, b, Modifiers::NONE);
        settle(&mut h, |a| a.busy == 0 && a.rename.is_none() && !a.here().loading && a.here().items.iter().any(|e| e.name == "w (2).txt"));
        assert!(t.0.join("b.png").exists() && t.0.join("w (1).txt").exists() && !t.0.join("a.txt").exists());
        h.key_press_modifiers(Modifiers::CTRL, Key::Z);
        settle(&mut h, |a| a.busy == 0 && !a.here().loading && a.here().items.iter().any(|e| e.name == "a.txt"));
        // Tab takes this name and goes to the next
        let a = at(&h, "a.txt");
        press(&mut h, a, Modifiers::NONE);
        h.key_press(Key::F2);
        write(&mut h, "z", Key::Tab);
        settle(&mut h, |a| a.busy == 0 && a.rename.as_ref().is_some_and(|r| r.path.ends_with("b.png")));
        write(&mut h, "y", Key::Enter);
        settle(&mut h, |a| a.busy == 0 && a.rename.is_none() && a.here().items.iter().any(|e| e.name == "y.png"));
        assert!(t.0.join("z.txt").exists() && t.0.join("y.png").exists());
    }
    #[test]
    fn the_cursor_stays_on_its_file_and_a_folder_that_goes_says_so() {
        let t = Temp::new("goes").with(&["in/", "in/b.txt", "in/c.txt", "in/d.txt"]);
        let mut h = open(&t);
        the(&mut h).keep_looking();
        the(&mut h).go(Some(t.0.join("in")));
        settle(&mut h, |a| a.here().items.len() == 3);
        assert_eq!(app(&h).prefs.recent.first(), Some(&t.0.join("in")));
        let c = at(&h, "c.txt");
        press(&mut h, c, Modifiers::NONE);
        std::fs::write(t.0.join("in/a.txt"), "").unwrap(); // by another program
        settle(&mut h, |a| a.here().items.len() == 4);
        let on = |h: &Harness<'static, Option<App>>| app(h).here().cursor.and_then(|c| app(h).here().at(c)).map(|e| e.name.clone());
        assert_eq!((chosen(&h), on(&h).as_deref()), (vec!["c.txt".to_string()], Some("c.txt")));
        std::fs::remove_file(t.0.join("in/c.txt")).unwrap();
        settle(&mut h, |a| a.here().items.len() == 3);
        assert!(chosen(&h).is_empty(), "nothing takes the place of what was chosen");
        h.key_press(Key::ArrowDown);
        h.step();
        assert_eq!(chosen(&h), ["d.txt"], "not from the top again");
        // the folder is deleted, and comes back
        std::fs::remove_dir_all(t.0.join("in")).unwrap();
        settle(&mut h, |a| a.here().error.is_some());
        assert!(app(&h).here().shown.is_empty() && !app(&h).prefs.recent.contains(&t.0.join("in")));
        std::fs::create_dir(t.0.join("in")).unwrap();
        std::fs::write(t.0.join("in/new.txt"), "").unwrap();
        settle(&mut h, |a| a.here().error.is_none() && a.here().items.len() == 1);
    }
    #[test]
    fn a_search_lives_through_what_happens_to_it() {
        let t = Temp::new("deep").with(&["x/", "x/achado 1.txt", "x/achado 2.txt", "achado 3.txt", "other.txt"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        the(&mut h).tab().find = "achado".into();
        the(&mut h).sifted();
        the(&mut h).act(Act::Deep, &ctx);
        // while it looks: it would never end
        the(&mut h).act(Act::Reload, &ctx);
        settle(&mut h, |a| a.here().looking.is_none() && a.here().shown.len() == 3);
        the(&mut h).act(Act::Hidden, &ctx);
        settle(&mut h, |a| a.here().looking.is_none() && a.here().shown.len() == 3);
        the(&mut h).act(Act::Hidden, &ctx);
        settle(&mut h, |a| a.here().looking.is_none() && a.here().shown.len() == 3);
        // one gets another name, one goes: the others are not looked for again
        let n = app(&h).here().find_path(&t.0.join("x/achado 1.txt")).or(app(&h).here().find_path(&t.0.join("x").join("achado 1.txt"))).unwrap();
        the(&mut h).tab().choose(n);
        the(&mut h).renamed(&Rename { path: t.0.join("x").join("achado 1.txt"), text: "novo.txt".into(), first: false, many: vec![] });
        settle(&mut h, |a| a.busy == 0 && a.here().chosen().any(|e| e.name == "novo.txt"));
        assert!(app(&h).here().looking.is_none() && app(&h).here().shown.len() == 3);
        the(&mut h).work(Do::Delete(vec![t.0.join("x").join("novo.txt")]), Did::Quiet);
        settle(&mut h, |a| a.busy == 0 && a.here().shown.len() == 2);
        // a new folder comes out of the search to get its name
        the(&mut h).act(Act::Folder, &ctx);
        settle(&mut h, |a| a.busy == 0 && a.rename.is_some() && a.here().hits.is_none() && a.here().items.iter().any(|e| e.name == "Nova pasta"));
    }
    #[test]
    fn tabs_close_come_back_and_change_places() {
        let t = Temp::new("tabs").with(&["a/", "b/", "c/"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        for d in ["a", "b", "c"] {
            the(&mut h).act(Act::Tab(Some(t.0.join(d))), &ctx);
        }
        let names = |h: &Harness<'static, Option<App>>| app(h).tabs.iter().skip(1).map(|t| named(t.dir.as_ref().unwrap())).collect::<Vec<_>>();
        assert_eq!(names(&h), ["a", "b", "c"]);
        h.key_press_modifiers(Modifiers::CTRL, Key::Tab);
        h.step();
        assert_eq!(app(&h).now, 0);
        the(&mut h).act(Act::Close(2), &ctx);
        assert_eq!(names(&h), ["a", "c"]);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::T);
        settle(&mut h, |a| a.tabs.len() == 4 && !a.here().loading);
        assert_eq!((names(&h), app(&h).now), (vec!["a".into(), "b".into(), "c".into()], 2));
        // the last one taken to the place of the second
        h.step();
        let of = |h: &Harness<'static, Option<App>>, n: &str| h.query_all_by_label(n).map(|n| n.rect()).find(|r| r.top() < 40.0).unwrap().center();
        let (from, to) = (of(&h, "c"), of(&h, "a"));
        h.event(Event::PointerMoved(from));
        h.step();
        h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.step();
        for k in 1..=8 {
            h.event(Event::PointerMoved(from.lerp(to, k as f32 / 8.0)));
            h.step();
        }
        h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.step();
        assert_eq!((names(&h), app(&h).now), (vec!["c".into(), "a".into(), "b".into()], 1));
        the(&mut h).act(Act::Others(1), &ctx);
        assert_eq!((app(&h).tabs.len(), app(&h).here().dir.clone()), (1, Some(t.0.join("c"))));
    }
    #[test]
    fn forty_tabs_stay_beside_the_buttons_of_the_window() {
        use egui_kittest::kittest::NodeT;
        let t = Temp::new("forty").with(&["a/"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        (0..40).for_each(|_| the(&mut h).act(Act::Tab(Some(t.0.join("a"))), &ctx));
        for now in [40, 0, 17, 40] {
            the(&mut h).act(Act::Pick(now), &ctx);
            (0..3).for_each(|_| h.step());
            let end = h.ctx.content_rect().right() - 46.0 * 3.0;
            let plus = h.get_by_label("Nova aba (Ctrl+T)").rect();
            assert!(plus.right() <= end, "{plus:?}");
            assert!(h.query_all_by_role(egui::accesskit::Role::Tab).any(|n| n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True) && n.rect().right() < plus.left()), "{now}");
        }
    }
    #[test]
    fn the_rectangle_of_the_mouse_and_the_other_keys() {
        let t = Temp::new("band").with(&["a.txt", "b.txt", "c.txt", "d.txt"]);
        let mut h = open(&t);
        // from the empty part below, up to the second one
        let (b, d) = (at(&h, "b.txt"), at(&h, "d.txt"));
        let (from, to) = (d + vec2(120.0, 70.0), b);
        h.event(Event::PointerMoved(from));
        h.step();
        h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.step();
        for k in 1..=6 {
            h.event(Event::PointerMoved(from.lerp(to, k as f32 / 6.0)));
            h.step();
        }
        h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.step();
        assert_eq!(chosen(&h), ["b.txt", "c.txt", "d.txt"]);
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        h.event(Event::Key { key: Key::C, physical_key: None, pressed: true, repeat: false, modifiers: ctrl | Modifiers::SHIFT });
        h.step();
        let text = h.output().platform_output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(s) = c { Some(s.clone()) } else { None });
        assert_eq!(text.map(|s| s.lines().count()), Some(3));
        for (m, k) in [(Modifiers::ALT, Key::D), (Modifiers::NONE, Key::F4), (ctrl, Key::L)] {
            h.key_press_modifiers(m, k);
            (0..3).for_each(|_| h.step());
            assert!(app(&h).address.is_some(), "{k:?}");
            h.key_press(Key::Escape);
            (0..3).for_each(|_| h.step());
            assert!(app(&h).address.is_none(), "{k:?}");
        }
        for (m, k) in [(Modifiers::NONE, Key::F3), (ctrl, Key::E), (ctrl, Key::F)] {
            h.key_press_modifiers(m, k);
            (0..3).for_each(|_| h.step());
            h.event(Event::Text("b".into()));
            (0..3).for_each(|_| h.step());
            assert_eq!(app(&h).here().find, "b", "{k:?}");
            h.key_press(Key::Escape);
            (0..3).for_each(|_| h.step());
            assert_eq!(app(&h).here().find, "", "{k:?}");
        }
    }
    #[test]
    fn too_much_is_not_opened_at_once() {
        let names: Vec<String> = (0..21).map(|n| format!("{n}.txt")).collect();
        let t = Temp::new("much").with(&names.iter().map(|s| &**s).collect::<Vec<_>>());
        let mut h = open(&t);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::A);
        h.step();
        h.key_press(Key::Enter);
        h.step();
        assert!(app(&h).toast.as_ref().is_some_and(|x| x.0.contains("20")));
    }
    #[test]
    fn a_disguised_program_is_asked_about() {
        let t = Temp::new("trick").with(&["foto.jpg.scr", "b.txt"]);
        let mut h = open(&t);
        let p = at(&h, "foto.jpg.scr");
        press(&mut h, p, Modifiers::NONE);
        h.key_press(Key::Enter);
        (0..12).for_each(|_| h.step());
        assert!(app(&h).risky.is_some() && h.query_by_label("Abrir mesmo assim").is_some());
        h.key_press(Key::Escape);
        (0..3).for_each(|_| h.step());
        assert!(app(&h).risky.is_none());
    }
    /// The files of a long copy arrive while the person already chose others: the Delete key would take the wrong ones.
    #[test]
    fn what_ends_later_does_not_take_the_choice_away() {
        let t = Temp::new("choice").with(&["a.txt", "b.txt", "new.txt"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        let done = || Done { new: vec![t.0.join("new.txt")], back: vec![Back::Bin(t.0.join("new.txt"))], ..Default::default() };
        let b = at(&h, "b.txt");
        press(&mut h, b, Modifiers::NONE);
        the(&mut h).done(done(), Did::Quiet, &([t.0.join("a.txt")].into(), String::new()), &ctx);
        settle(&mut h, |a| !a.here().loading);
        assert_eq!(chosen(&h), ["b.txt"]);
        the(&mut h).done(done(), Did::Quiet, &([t.0.join("b.txt")].into(), String::new()), &ctx);
        settle(&mut h, |a| !a.here().loading);
        assert_eq!(chosen(&h), ["new.txt"]);
    }
    #[test]
    fn undo_goes_one_at_a_time_and_is_not_lost() {
        let t = Temp::new("undo").with(&["a.txt", "d/"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        the(&mut h).work(Do::Rename(vec![(t.0.join("a.txt"), "b.txt".into())]), Did::Quiet);
        settle(&mut h, |a| a.busy == 0);
        the(&mut h).work(Do::Move(vec![t.0.join("b.txt")], t.0.join("d")), Did::Moved);
        settle(&mut h, |a| a.busy == 0);
        assert!(t.0.join("d/b.txt").exists() && app(&h).toast.as_ref().is_some_and(|x| x.1));
        the(&mut h).act(Act::Undo, &ctx);
        the(&mut h).act(Act::Undo, &ctx); // before the first one ended, and it needs it
        settle(&mut h, |a| a.busy == 0 && a.undo.is_empty());
        assert!(t.0.join("a.txt").exists() && !t.0.join("d/b.txt").exists());
        // an archive is coming out: it says so, instead of keeping quiet and undoing it at the end
        let job = Arc::new(Job::default());
        let a = the(&mut h);
        (a.busy, a.undo) = (1, vec![vec![Back::Bin(t.0.join("x"))]]);
        a.jobs.push((job.clone(), "x".into()));
        a.act(Act::Undo, &ctx);
        assert!(a.toast.as_ref().is_some_and(|x| x.0.contains("espere")) && a.undo_next == 0 && a.undo.len() == 1);
        (a.busy, a.undo) = (0, vec![]);
        a.jobs.clear();
        // given up in a window of Windows: it can still go back
        let a = the(&mut h);
        (a.toast, a.undoing) = (None, Some(vec![Back::Bin(t.0.join("x"))]));
        a.done(Done { stopped: true, left: vec![Back::Bin(t.0.join("x"))], ..Default::default() }, Did::Undone, &Default::default(), &ctx);
        assert!(a.can_undo() && a.toast.is_none());
    }
    #[test]
    fn a_copy_over_another_file_says_it_does_not_come_back() {
        let t = Temp::new("over").with(&["a.txt"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        the(&mut h).work(Do::Rename(vec![(t.0.join("a.txt"), "b.txt".into())]), Did::Quiet);
        settle(&mut h, |a| a.busy == 0);
        let over = || Done { new: vec![t.0.join("b.txt")], ..Default::default() };
        the(&mut h).done(over(), Did::Quiet, &Default::default(), &ctx);
        assert!(app(&h).toast.as_ref().is_some_and(|x| x.0.starts_with("1 substituiu") && !x.1), "{:?}", app(&h).toast);
        // Ctrl+Z is about the copy, and leaves the name from before alone
        the(&mut h).act(Act::Undo, &ctx);
        assert!(app(&h).busy == 0 && app(&h).toast.as_ref().is_some_and(|x| x.0.contains("não dá para desfazer")));
        assert!(t.0.join("b.txt").exists());
        // the next one takes that back
        the(&mut h).act(Act::Undo, &ctx);
        settle(&mut h, |a| a.busy == 0 && !a.can_undo());
        assert!(t.0.join("a.txt").exists());
        // some are new and one took a place: what is new goes back
        let some = Done { new: vec![t.0.join("a.txt"), t.0.join("c.txt")], back: vec![Back::Bin(t.0.join("c.txt"))], ..Default::default() };
        the(&mut h).done(some, Did::Quiet, &Default::default(), &ctx);
        assert!(app(&h).toast.as_ref().is_some_and(|x| x.1) && app(&h).undo.len() == 1);
    }
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_the_window_asks_about_two_with_the_same_name() {
        let _sweep = crate::shell::tests::sweep();
        let t = Temp::new("work-clash").with(&["a.txt", "b.txt", "c.txt", "to/", "to/a.txt", "to/b.txt", "to/c.txt"]);
        let read = |s: &str| std::fs::read_to_string(t.0.join(s)).unwrap_or_default();
        let mut h = open(&t);
        let all: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt"].map(|n| t.0.join(n)).into();
        let go = |h: &mut Harness<'static, Option<App>>| {
            the(h).work(Do::Copy(all.clone(), t.0.join("to")), Did::Quiet);
            settle(h, |a| a.tasks.iter().any(|t| t.asked().is_some()));
            (0..3).for_each(|_| h.step());
        };
        // Escape: nothing is done, and nothing is said
        go(&mut h);
        h.key_press(Key::Escape);
        settle(&mut h, |a| a.busy == 0);
        assert!(read("to/a.txt") == "to/a.txt" && app(&h).toast.is_none() && app(&h).failed.is_none() && app(&h).tasks.is_empty());
        // the first one takes the place, and the others get a number
        go(&mut h);
        h.get_by_label("Substituir").click();
        settle(&mut h, |a| a.tasks.iter().any(|t| matches!(t.asked(), Some(crate::task::Ask::Clash(c)) if c.left == 2)));
        (0..3).for_each(|_| h.step());
        h.get_by_label("Fazer o mesmo com o outro").click();
        (0..3).for_each(|_| h.step());
        h.get_by_label("Manter os dois").click();
        settle(&mut h, |a| a.busy == 0);
        assert_eq!(["to/a.txt", "to/b.txt", "to/b (2).txt", "to/c.txt", "to/c (2).txt"].map(read), ["a.txt", "to/b.txt", "b.txt", "to/c.txt", "c.txt"]);
        assert!(app(&h).toast.as_ref().is_some_and(|x| x.0.starts_with("1 substituiu") && x.1) && !app(&h).every, "{:?}", app(&h).toast);
    }
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_what_could_not_be_done_is_told_and_tried_again() {
        use std::os::windows::fs::OpenOptionsExt;
        let _sweep = crate::shell::tests::sweep();
        let t = Temp::new("work-fail").with(&["a.txt", "b.txt", "to/"]);
        let mut h = open(&t);
        let f = std::fs::File::options().read(true).share_mode(0).open(t.0.join("a.txt")).unwrap();
        the(&mut h).work(Do::Move(vec![t.0.join("a.txt"), t.0.join("b.txt")], t.0.join("to")), Did::Moved);
        settle(&mut h, |a| a.busy == 0);
        (0..3).for_each(|_| h.step());
        assert!(t.0.join("to/b.txt").exists() && t.0.join("a.txt").exists());
        let l = &app(&h).failed.as_ref().unwrap().list;
        assert!(l.len() == 1 && l[0].0.ends_with("a.txt") && l[0].1.starts_with("Está aberto em"), "{l:?}");
        drop(f);
        h.get_by_label("Tentar de novo").click();
        settle(&mut h, |a| a.busy == 0 && a.failed.is_none());
        assert!(t.0.join("to/a.txt").exists() && !t.0.join("a.txt").exists());
    }
    #[test]
    fn the_wheel_with_ctrl_and_the_cursor_alone() {
        let t = Temp::new("wheel").with(&["a.txt", "b.txt", "c.txt"]);
        let mut h = open(&t);
        let a = at(&h, "a.txt");
        press(&mut h, a, Modifiers::NONE);
        h.key_press_modifiers(Modifiers::CTRL, Key::ArrowDown);
        h.step();
        h.key_press_modifiers(Modifiers::CTRL, Key::ArrowDown);
        h.step();
        assert_eq!(chosen(&h), ["a.txt"]);
        h.key_press_modifiers(Modifiers::CTRL, Key::Space);
        h.step();
        assert_eq!(chosen(&h), ["a.txt", "c.txt"]);
        let wheel = |up: f32, h: &mut Harness<'static, Option<App>>| {
            h.event(Event::ModifiersChanged(Modifiers::CTRL | Modifiers::COMMAND));
            h.event(Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, up), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::CTRL | Modifiers::COMMAND });
            (0..30).for_each(|_| h.step());
            h.event(Event::ModifiersChanged(Modifiers::NONE));
            h.step();
            app(h).here().order.view
        };
        let up = [wheel(1.0, &mut h), wheel(1.0, &mut h), wheel(1.0, &mut h)];
        assert_eq!(up, [View::List, View::Tiles, View::Medium]);
        assert_eq!(wheel(-1.0, &mut h), View::Tiles);
    }
    /// Nothing moves: nothing is drawn, and the PC of the person rests.
    #[test]
    fn at_rest_nothing_is_drawn() {
        let t = Temp::new("rest").with(&["dir/", "a.txt", "b.png"]);
        let mut h = open(&t);
        let a = at(&h, "a.txt");
        press(&mut h, a, Modifiers::NONE);
        std::thread::sleep(Duration::from_millis(600));
        (0..120).for_each(|_| h.step());
        h.run();
        the(&mut h).go(None);
        (0..120).for_each(|_| h.step());
        h.run();
    }
    #[test]
    fn pictures_that_went_by_leave_the_memory() {
        let t = Temp::new("pics").with(&["a.txt"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        for n in 0..400 {
            let i = ctx.load_texture("x", ColorImage::filled([512, 512], egui::Color32::RED), Default::default());
            the(&mut h).pics.insert((t.0.join(format!("{n}.png")), 512), (Some(i), 0));
        }
        (0..4).for_each(|_| h.step());
        let all: usize = app(&h).pics.values().filter_map(|x| x.0.as_ref()).map(|t| t.byte_size()).sum();
        assert!(all <= 256 << 20 && all > 100 << 20, "{all}");
        // the ones that nobody waits for any more are not made
        for n in 0..500 {
            the(&mut h).pic(&t.0.join(format!("late {n}.png")), 128, false);
        }
        (0..5).for_each(|_| h.step());
        assert!(app(&h).pics.values().filter(|x| x.0.is_none()).count() < 60);
    }
    #[test]
    fn a_long_message_stays_in_the_window() {
        let t = Temp::new("toast").with(&["a.txt"]);
        let mut h = open(&t);
        h.set_size(vec2(640.0, 420.0));
        for undo in [false, true] {
            let s = format!("O compactado ficou SEM estes arquivos: {}.pdf", "um nome comprido ".repeat(14));
            the(&mut h).toast = Some((s.clone(), undo, 1e9));
            (0..20).for_each(|_| h.step());
            let r = h.get_by_label(&s).rect();
            let b = h.query_by_label("Desfazer").map(|b| b.rect());
            assert!(r.left() > 208.0 && r.right() < 640.0 && r.bottom() < 420.0 && r.top() > 86.0, "{r:?}");
            assert!(b.is_none_or(|b| b.right() < 640.0 && b.left() >= r.right()) && b.is_some() == undo, "{b:?}");
        }
    }
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_the_panel_follows_the_file_and_ctrl_d_bins_it() {
        let _sweep = crate::shell::tests::sweep();
        let t = Temp::new("work-look").with(&["a.txt", "d/", "d/b.txt"]);
        let mut h = open(&t);
        h.set_size(vec2(1180.0, 740.0));
        let a = at(&h, "a.txt");
        press(&mut h, a, Modifiers::NONE);
        settle(&mut h, |a| a.look.text.as_deref() == Some("a.txt"));
        std::fs::write(t.0.join("a.txt"), "another").unwrap(); // by another program
        the(&mut h).load();
        settle(&mut h, |a| a.look.text.as_deref() == Some("another"));
        let d = at(&h, "d");
        press(&mut h, d, Modifiers::NONE);
        settle(&mut h, |a| a.look.weight == Some((1, 0, 7)));
        assert_eq!(app(&h).look.text, None);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::D);
        settle(&mut h, |a| a.busy == 0 && !a.here().loading && a.here().items.len() == 1);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::Z);
        settle(&mut h, |a| a.busy == 0 && !a.here().loading && a.here().items.len() == 2);
        assert!(t.0.join("d").join("b.txt").exists());
    }
    /// A long copy ends while the person writes in the search: what was written stays.
    #[test]
    fn what_ends_later_does_not_take_the_search_away() {
        let t = Temp::new("typing").with(&["a.txt", "b.txt", "new.txt"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        let done = || Done { new: vec![t.0.join("new.txt")], ..Default::default() };
        the(&mut h).tab().find = "b".into();
        the(&mut h).sifted();
        the(&mut h).done(done(), Did::Quiet, &Default::default(), &ctx);
        settle(&mut h, |a| !a.here().loading);
        assert_eq!((app(&h).here().find.as_str(), app(&h).here().shown.len()), ("b", 1));
        // nothing was written meanwhile: the new one comes into sight
        the(&mut h).done(done(), Did::Quiet, &(HashSet::new(), "b".into()), &ctx);
        settle(&mut h, |a| !a.here().loading);
        assert_eq!((app(&h).here().find.as_str(), chosen(&h)), ("", vec!["new.txt".to_string()]));
    }
    fn carry_to(h: &mut Harness<'static, Option<App>>, from: Pos2, to: Pos2) {
        h.event(Event::PointerMoved(from));
        h.step();
        h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.step();
        for k in 1..=6 {
            h.event(Event::PointerMoved(from.lerp(to, k as f32 / 6.0)));
            h.step();
        }
        h.step();
        h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        (0..3).for_each(|_| h.step());
    }
    /// What a search found is in many folders: a hand that shakes over the list must not take a file out of its own.
    #[test]
    fn a_result_let_go_on_the_list_stays_where_it_was() {
        let t = Temp::new("shake").with(&["x/", "x/achado 1.txt", "achado 2.txt", "achado pasta/"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        the(&mut h).tab().find = "achado".into();
        the(&mut h).act(Act::Deep, &ctx);
        settle(&mut h, |a| a.here().looking.is_none() && a.here().shown.len() == 3);
        let a = at(&h, "achado 1.txt");
        carry_to(&mut h, a, a + vec2(60.0, 150.0));
        settle(&mut h, |a| a.busy == 0);
        assert!(t.0.join("x/achado 1.txt").exists(), "{:?}", app(&h).toast);
        // two of different folders get no name together, and it says why
        the(&mut h).tab().all();
        the(&mut h).act(Act::Rename, &ctx);
        assert!(app(&h).rename.is_none() && app(&h).toast.is_some());
        the(&mut h).tab().none();
        // onto a folder that was found, it goes
        let (a, d) = (at(&h, "achado 1.txt"), at(&h, "achado pasta"));
        carry_to(&mut h, a, d);
        settle(&mut h, |a| a.busy == 0);
        assert!(t.0.join("achado pasta/achado 1.txt").exists());
    }
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_a_key_that_is_held_counts_once() {
        let _sweep = crate::shell::tests::sweep();
        let t = Temp::new("work-held").with(&["a.txt", "b.txt", "c.txt"]);
        let mut h = open(&t);
        for (a, b) in [("a.txt", "a2.txt"), ("b.txt", "b2.txt"), ("c.txt", "c2.txt")] {
            the(&mut h).work(Do::Rename(vec![(t.0.join(a), b.into())]), Did::Quiet);
            settle(&mut h, |a| a.busy == 0);
        }
        settle(&mut h, |a| !a.here().loading && a.here().items.iter().any(|e| e.name == "c2.txt"));
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let down = |h: &mut Harness<'static, Option<App>>, key, modifiers| {
            for repeat in [false, true, true, true, true] {
                h.event(Event::Key { key, physical_key: None, pressed: true, repeat, modifiers });
                h.step();
            }
            h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
            settle(h, |a| a.busy == 0);
            settle(h, |a| !a.here().loading);
        };
        down(&mut h, Key::Z, ctrl);
        let l = |h: &Harness<'static, Option<App>>| app(h).here().items.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(l(&h), ["a2.txt", "b2.txt", "c.txt"], "one at a time");
        let p = at(&h, "a2.txt");
        press(&mut h, p, Modifiers::NONE);
        down(&mut h, Key::Delete, Modifiers::NONE);
        assert_eq!(l(&h), ["b2.txt", "c.txt"]);
        down(&mut h, Key::N, ctrl | Modifiers::SHIFT);
        assert_eq!(l(&h), ["Nova pasta", "b2.txt", "c.txt"]);
        h.key_press(Key::Escape);
        (0..3).for_each(|_| h.step());
        down(&mut h, Key::T, ctrl);
        assert_eq!(app(&h).tabs.len(), 2);
        // twice before the first one ends: the second has nothing to delete, and says nothing
        let ctx = h.ctx.clone();
        the(&mut h).act(Act::Close(1), &ctx);
        settle(&mut h, |a| !a.here().loading && !a.here().items.is_empty());
        let p = at(&h, "c.txt");
        press(&mut h, p, Modifiers::NONE);
        for _ in 0..2 {
            the(&mut h).act(Act::Bin, &ctx);
        }
        assert_eq!(app(&h).busy, 1);
        settle(&mut h, |a| a.busy == 0);
        assert!(app(&h).toast.as_ref().is_some_and(|x| x.1), "{:?}", app(&h).toast);
        // and writing, a key that is held writes
        h.key_press_modifiers(ctrl, Key::F);
        write(&mut h, "bbbb", Key::ArrowRight);
        for repeat in [false, true, true] {
            h.event(Event::Key { key: Key::Backspace, physical_key: None, pressed: true, repeat, modifiers: Modifiers::NONE });
            h.step();
        }
        assert_eq!(app(&h).here().find, "b");
    }
    /// How many went, what cannot come back, and which of the archives is a bad one.
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_what_is_said_is_what_happened() {
        let _sweep = crate::shell::tests::sweep();
        let t = Temp::new("work-said").with(&["a.txt", "bad.zip", "bad2.zip", "to/", "to/a.txt", "b.txt", "d/", "d/x.txt", "to/d/"]);
        let mut h = open(&t);
        let ctx = h.ctx.clone();
        let said = |h: &Harness<'static, Option<App>>| app(h).toast.clone().map(|x| (x.0, x.1)).unwrap();
        pack::work(&Work::In(vec![t.0.join("a.txt")], t.0.join("good.zip")), None, &Job::default(), 0, &crate::shell::tests::quiet(), &|_| {}).unwrap();
        the(&mut h).pack(["bad.zip", "good.zip", "bad2.zip"].map(|s| Work::Out(t.0.join(s), To::Folder)).into(), None);
        settle(&mut h, |a| a.busy == 0);
        let s = said(&h).0;
        assert!(s.contains("bad.zip: ") && s.contains("bad2.zip: ") && !s.contains("good") && app(&h).undo.len() == 1, "{s}");
        the(&mut h).pack(vec![Work::Out(t.0.join("bad.zip"), To::Folder)], None);
        settle(&mut h, |a| a.busy == 0);
        assert!(!said(&h).0.contains("bad.zip"), "only one: it is known which");
        // one took the place of another, and that one cannot come back
        the(&mut h).work(Do::Move(["a.txt", "b.txt", "d"].map(|n| t.0.join(n)).into(), t.0.join("to")), Did::Moved);
        settle(&mut h, |a| a.tasks.iter().any(|t| t.asked().is_some()));
        app(&h).tasks[0].answer(crate::task::Answer::Replace, false);
        settle(&mut h, |a| a.busy == 0);
        let s = said(&h);
        assert!(s.0.starts_with("3 itens movidos. 1 ") && s.1, "{s:?}");
        // only a part goes back: it says so, and the rest can still go
        let a = the(&mut h);
        a.undoing = Some(vec![]);
        a.done(Done { new: vec![t.0.join("b.txt")], stopped: true, left: vec![Back::Bin(t.0.join("bad2.zip"))], ..Default::default() }, Did::Undone, &Default::default(), &ctx);
        let n = app(&h).undo.len();
        assert!(said(&h).1 && !said(&h).0.contains("Desfeito"));
        the(&mut h).act(Act::Undo, &ctx);
        assert_eq!(app(&h).undo.len(), n - 1);
        settle(&mut h, |a| a.busy == 0);
        assert_eq!(said(&h), ("Desfeito".to_string(), false));
    }
    #[test]
    fn what_is_written_in_the_address() {
        let t = Temp::new("Address").with(&["Sub/", "a.txt"]);
        let mut h = open(&t);
        let recent = app(&h).prefs.recent.clone();
        the(&mut h).visit("sub".into());
        settle(&mut h, |a| a.here().dir.as_ref().is_some_and(|d| d.to_string_lossy().ends_with("Sub")) && !a.here().loading);
        the(&mut h).visit("nao existe".into());
        settle(&mut h, |a| a.here().error.as_ref().is_some_and(|e| e.contains("não existe")));
        assert_eq!(app(&h).prefs.recent.len(), recent.len() + 1);
        the(&mut h).visit("..".into());
        settle(&mut h, |a| a.here().error.is_none() && !a.here().loading);
        let ctx = h.ctx.clone();
        the(&mut h).act(Act::Back, &ctx);
        the(&mut h).act(Act::Back, &ctx);
        settle(&mut h, |a| a.here().error.is_none() && a.here().dir.as_ref().is_some_and(|d| d.ends_with("Sub")));
    }
    #[test]
    fn the_disks_of_others_come_later() {
        let t = Temp::new("net").with(&["a.txt"]);
        let mut h = open(&t);
        let d = |l: char, icon| Drive { root: format!("{l}:\\").into(), name: String::new(), icon, all: 0, free: 0, shut: icon == "Network" };
        std::thread::sleep(Duration::from_millis(300));
        h.step();
        let post = app(&h).post.clone();
        post.send(News::Drives(true, vec![d('Z', "Network")]));
        post.send(News::Drives(false, vec![d('D', "Usb"), d('C', "HardDrive")]));
        h.step();
        assert_eq!(app(&h).drives.iter().map(|d| d.root.display().to_string()).collect::<Vec<_>>(), ["C:\\", "D:\\", "Z:\\"]);
        the(&mut h).go(None);
        (0..3).for_each(|_| h.step());
    }
    #[test]
    fn words_and_commands() {
        let t = I18n::new(dh_core::i18n::Lang::En);
        assert_eq!(wt_args(Path::new(r"C:\a;calc.exe b")), "-d \"C:/a\\;calc.exe b\"");
        assert!(["a:b", "a\tb", "nul.txt", "LPT1", "aux"].iter().all(|n| refused(&t, n).is_some()) && refused(&t, &"é".repeat(256)).is_some());
        assert!(["console.txt", "com", "com10", "nulo", ".git", "a.b.c"].iter().all(|n| refused(&t, n).is_none()));
        let l = [r"C:\x\a.jpg", r"C:\x\b.PNG", r"C:\x\p (3).jpg"].map(PathBuf::from);
        let names = |name: &str, there: &str| shell::numbered(&l, name, |p| p.ends_with(there) || p.ends_with("p (3).jpg")).into_iter().map(|x| x.1).collect::<Vec<_>>();
        assert_eq!(names("p", "none"), ["p (1).jpg", "p (2).PNG"], "the third has its name already");
        assert_eq!(names("p.jpg", "p (1).jpg"), ["p (2).jpg", "p (3).PNG", "p (4).jpg"]);
        for code in [2, 3, 5, 21, 53, 1231, 267] {
            assert!(!why(&t, &std::io::Error::from_raw_os_error(code)).contains("os error"), "{code}");
        }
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
            pack::work(&Work::In(vec![t.0.join("a.txt")], t.0.join(s)), Some("abc"), &Job::default(), 0, &crate::shell::tests::quiet(), &|_| {}).unwrap();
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
    /// Everything in the temporary folder.
    #[test]
    fn an_archive_opens_as_a_folder_and_nothing_in_it_changes() {
        let t = Temp::new("inner").with(&["p/", "p/sub/", "p/sub/fundo.txt", "p/é [1].txt", "fora.txt", "to/"]);
        let quiet = crate::shell::tests::quiet();
        let pack = |l: Vec<PathBuf>, out: &str, word| _ = pack::work(&Work::In(l, t.0.join(out)), word, &Job::default(), 0, &quiet, &|_| {}).unwrap();
        pack(vec![t.0.join("p"), t.0.join("fora.txt")], "a.7z", None);
        pack(vec![t.0.join("a.7z"), t.0.join("p")], "b.zip", None);
        pack(vec![t.0.join("fora.txt")], "s.7z", Some("abc"));
        let (z, seven) = (t.0.join("b.zip"), t.0.join("a.7z"));
        let size = std::fs::metadata(&seven).unwrap().len();
        let mut h = open(&t);
        let p = at(&h, "a.7z");
        press(&mut h, p, Modifiers::NONE);
        press(&mut h, p, Modifiers::NONE);
        settle(&mut h, |a| a.here().dir.as_deref() == Some(&seven) && !a.here().loading);
        assert_eq!(app(&h).here().items.iter().map(|e| (e.name.as_str(), e.dir)).collect::<Vec<_>>(), [("p", true), ("fora.txt", false)]);
        assert!(app(&h).here().packed && h.query_by_label("Extrair tudo").is_some());
        let act = |h: &mut Harness<'static, Option<App>>, a: Act| { let c = h.ctx.clone(); h.state_mut().as_mut().unwrap().act(a, &c) };
        // nothing in it changes, whoever asks
        h.key_press_modifiers(Modifiers::CTRL, Key::A);
        h.step();
        for a in [Act::Bin, Act::Delete, Act::Rename, Act::Folder, Act::File, Act::Cut, Act::Pack(".zip", false), Act::Drop(vec![t.0.join("fora.txt")], seven.join("p"), true)] {
            h.state_mut().as_mut().unwrap().toast = None;
            act(&mut h, a);
            assert!(app(&h).toast.is_some() && app(&h).busy == 0 && app(&h).rename.is_none() && app(&h).doomed.is_none());
        }
        assert!(t.0.join("fora.txt").is_file() && std::fs::metadata(&seven).unwrap().len() == size);
        // in, up, and out of it
        act(&mut h, Act::Go(seven.join("p")));
        settle(&mut h, |a| a.here().items.iter().any(|e| e.name == "é [1].txt" && e.size > 0));
        act(&mut h, Act::Up);
        settle(&mut h, |a| a.here().dir.as_deref() == Some(&seven) && !a.here().loading);
        act(&mut h, Act::Up);
        settle(&mut h, |a| a.here().dir.as_deref() == Some(&t.0) && !a.here().loading && !a.here().packed);
        // some of it to another folder, as a drag does
        act(&mut h, Act::Drop(vec![seven.join("p").join("sub"), seven.join("fora.txt")], t.0.join("to"), false));
        settle(&mut h, |a| a.busy == 0 && a.jobs.is_empty());
        assert_eq!((std::fs::read_to_string(t.0.join("to/sub/fundo.txt")).unwrap(), t.0.join("to/fora.txt").is_file(), t.0.join("to/p").exists()), ("p/sub/fundo.txt".into(), true, false));
        // an archive in an archive
        act(&mut h, Act::Go(z.clone()));
        settle(&mut h, |a| a.here().items.iter().any(|e| e.name == "a.7z"));
        let p = at(&h, "a.7z");
        press(&mut h, p, Modifiers::NONE);
        press(&mut h, p, Modifiers::NONE);
        settle(&mut h, |a| a.here().packed && a.here().items.iter().any(|e| e.name == "fora.txt"));
        assert!(app(&h).here().dir.as_ref().unwrap().starts_with(std::env::temp_dir()));
        // one with a password shows nothing until it is written
        act(&mut h, Act::Go(t.0.join("s.7z")));
        settle(&mut h, |a| a.word.is_some());
        assert!(app(&h).here().items.is_empty());
        let s = h.state_mut().as_mut().unwrap();
        let w = s.word.take().unwrap();
        s.pack(vec![w.what], Some("abc".into()));
        settle(&mut h, |a| a.here().items.iter().any(|e| e.name == "fora.txt"));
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
